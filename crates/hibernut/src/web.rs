//! Local web UI + background scheduler.
//!
//! Listens on 127.0.0.1 only. Every request must carry the per-install token
//! (cookie set by opening the URL `hibernut web` prints), and the Host header
//! must be the loopback address, which blocks DNS-rebinding pages.

use crate::agents::{self, AgentKind};
use crate::config::{Config, Destination, DestinationKind, Paths};
use crate::crypto::KeyError;
use crate::engine::{ArchiveMode, ArchiveReport, ArchiveSelect, Engine, PathGone, Progress, RestoreOpts};
use crate::i18n::s;
use crate::index::{Filter, State};
use crate::usage::{self, Range, RequestFilter, Scope, Sort};
use crate::util::now_ms;
use anyhow::{Context, Result};
use axum::{
    body::Body,
    extract::{Path as AxPath, Query, Request, State as AxState},
    http::{header, HeaderMap, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Redirect, Response},
    routing::{delete, get, post},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};

const INDEX_HTML: &str = include_str!("../ui/index.html");
const APP_JS: &str = include_str!("../ui/app.js");
const APP_CSS: &str = include_str!("../ui/app.css");

#[derive(Default, Clone, serde::Serialize)]
pub struct Job {
    pub running: bool,
    pub kind: String,
    /// The stages this job goes through, in order (only for archiving). With
    /// many sessions it goes through them more than once.
    pub steps: Vec<&'static str>,
    pub stage: String,
    pub done: usize,
    pub total: usize,
    pub detail: String,
    pub started: i64,
    pub finished: i64,
    pub result: Value,
    pub error: String,
    /// What kind of error, as in `ApiError`; empty for most.
    pub code: String,
}

pub struct App {
    reader: Mutex<Engine>,
    /// For what may take long, see `read_slowly`. Opened when it's needed.
    slow_reader: Mutex<Option<Engine>>,
    job: Mutex<Job>,
    scan: Mutex<ScanState>,
    backfill_running: AtomicBool,
    /// The index is damaged. `reader` has closed it, and a new one is on its way.
    index_damaged: AtomicBool,
    token: String,
    port: u16,
}

type Shared = Arc<App>;

/// Background scan of the agents' session folders. The first one on a big
/// machine can take tens of seconds, so it never runs inside a request.
#[derive(Clone, Default, Serialize)]
pub struct ScanState {
    pub running: bool,
    /// "scan" (the session list) or "usage" (token counts).
    pub stage: String,
    pub done: usize,
    pub total: usize,
    #[serde(skip)]
    last: i64,
}

/// Rescan in the background if the last scan is older than five minutes.
fn kick_scan(app: &Shared) {
    kick_scan_after(app, 300_000)
}

/// Rescan in the background if the last scan is older than `age_ms`.
fn kick_scan_after(app: &Shared, age_ms: i64) {
    {
        let mut s = app.scan.lock().unwrap();
        // One in the future: the clock was set back.
        if s.running || (0..age_ms).contains(&(now_ms() - s.last)) {
            return;
        }
        *s = ScanState { running: true, ..Default::default() };
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let paths = app.reader.lock().unwrap_or_else(std::sync::PoisonError::into_inner).paths.clone();
        let mend = app.index_damaged.load(Ordering::SeqCst);
        let progress = |stage: &str, done: usize, total: usize, _: &str| {
            let mut s = app.scan.lock().unwrap();
            if s.stage != stage {
                s.stage = stage.into();
            }
            s.done = done;
            s.total = total;
        };
        let res = no_panic(|| {
            if mend {
                Engine::replace_damaged(&paths)?;
                app.index_damaged.store(false, Ordering::SeqCst);
            }
            let mut e = Engine::open_at(paths)?;
            // The first scan is what the window is waiting for; later ones
            // just keep the list fresh and shouldn't make the machine feel slow.
            if e.index.kv_get("last_scan")?.is_some() && e.usage_ready() {
                crate::util::background_thread();
            }
            e.scan(&progress)?;
            // Search can start on the sessions while their usage is counted.
            kick_index(&app);
            e.index.kv_set("last_scan", &now_ms().to_string())?;
            e.scan_usage(&progress)?;
            Ok(())
        });
        if let Err(e) = &res {
            eprintln!("[{}] scan failed: {e:#}", chrono::Local::now().format("%F %T"));
        }
        let mut s = app.scan.lock().unwrap();
        s.running = false;
        // One that is still in the way of a new index is tried again soon.
        s.last = if mend && app.index_damaged.load(Ordering::SeqCst) { 0 } else { now_ms() };
        drop(s);
        // Not twice in a row: a new index didn't help then.
        if !mend {
            let _ = check_index(&app, res);
            if app.index_damaged.load(Ordering::SeqCst) {
                kick_scan_after(&app, 0);
            }
        }
        crate::util::release_memory();
        kick_index(&app);
    });
}

/// If SQLite found the index damaged, make a new one in the background. Until
/// then the page shows none, like at the first scan.
fn check_index<T>(app: &Shared, r: Result<T>) -> Result<T> {
    match r {
        Err(e) if crate::index::is_damaged(&e) => {
            app.index_damaged.store(true, Ordering::SeqCst);
            // Windows can't move a file that is open.
            app.reader.lock().unwrap_or_else(std::sync::PoisonError::into_inner).index = crate::index::Index::open_memory()?;
            // If it's at work, it does this itself.
            if let Ok(mut slow) = app.slow_reader.try_lock() {
                *slow = None;
            }
            kick_scan_after(app, 0);
            Err(being_rebuilt())
        }
        r => r,
    }
}

fn being_rebuilt() -> anyhow::Error {
    anyhow::anyhow!("{}", s("搜索索引已损坏，正在重建，请稍后再试", "The search index is damaged and is being rebuilt. Try again in a moment"))
}

/// Make what is new searchable, unless paused: the text of every session right
/// away, on one thread and in small writes so requests aren't held up; then
/// the vectors, for as long as no job is running. That may take hours, so it
/// isn't a job itself: it would be in the way of every other one.
fn kick_index(app: &Shared) {
    if app.backfill_running.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_ok() {
        index_round(app.clone());
    }
}

/// How long vectors are worked on before looking for new text again.
const INDEX_ROUND: std::time::Duration = std::time::Duration::from_secs(60);

/// One round of `kick_index`, and the next one if there is more to do. Each on
/// a thread of its own, as the one that makes vectors has its priority lowered.
fn index_round(app: Shared) {
    std::thread::spawn(move || {
        let paths = app.reader.lock().unwrap_or_else(std::sync::PoisonError::into_inner).paths.clone();
        let job = || app.job.lock().unwrap().running;
        let mut more = false;
        let res = no_panic(|| {
            let mut e = Engine::open_at(paths)?;
            if crate::recall::paused(&e)? {
                return Ok(());
            }
            crate::recall::catch_up(&e, std::time::Duration::MAX, || !crate::recall::paused(&e).unwrap_or(true))?;
            let busy = job() || app.scan.lock().unwrap().running;
            if !busy && !crate::recall::paused(&e)? && lacks_vectors(&e)? {
                let t0 = std::time::Instant::now();
                let rep = crate::recall::embed(&mut e, &|| t0.elapsed() < INDEX_ROUND && !job())?;
                // What fails is tried again later, not at once.
                more = !rep.paused && rep.chunks_embedded + rep.indexed_sessions > 0 && !job();
            }
            Ok(())
        });
        if let Err(e) = check_index(&app, res) {
            eprintln!("[{}] indexing skipped: {e:#}", chrono::Local::now().format("%F %T"));
        }
        if more {
            return index_round(app);
        }
        app.backfill_running.store(false, Ordering::SeqCst);
        crate::util::release_memory();
    });
}

/// Asked twice a minute, so not by `semantic_status`, which reads far more.
fn lacks_vectors(e: &Engine) -> Result<bool> {
    let model = crate::recall::model_in_use(&e.paths);
    if model.is_empty() {
        return Ok(false);
    }
    let c = crate::recall::coverage(&e.index, &model)?;
    Ok(c.embedded_sessions < c.discovered_sessions)
}

fn token_file(paths: &Paths) -> std::path::PathBuf {
    paths.data_dir.join("web-token")
}

pub fn load_token(paths: &Paths) -> Result<String> {
    let f = token_file(paths);
    if let Ok(t) = std::fs::read_to_string(&f) {
        if t.trim().len() >= 32 {
            return Ok(t.trim().to_string());
        }
    }
    let t = hex::encode(rand::random::<[u8; 24]>());
    crate::util::write_atomic(&f, t.as_bytes())?;
    Ok(t)
}

pub fn ui_url(port: u16, token: &str) -> String {
    format!("http://127.0.0.1:{port}/?token={token}")
}

fn open_browser(url: &str) {
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(url).spawn();
    #[cfg(target_os = "linux")]
    let _ = std::process::Command::new("xdg-open").arg(url).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn();
    #[cfg(target_os = "windows")]
    let _ = std::process::Command::new("cmd").args(["/C", "start", "", url]).spawn();
}

fn daemon_alive(port: u16) -> bool {
    std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), std::time::Duration::from_millis(300)).is_ok()
}

/// `hibernut web`: reuse the running daemon if there is one, else serve here.
pub fn run_foreground(open: bool) -> Result<()> {
    let paths = Paths::resolve()?;
    let cfg = Config::load_or_init(&paths)?;
    crate::i18n::set(&cfg.language);
    let token = load_token(&paths)?;
    let url = ui_url(cfg.web.port, &token);
    if daemon_alive(cfg.web.port) {
        println!("{}", crate::t!("hibernut 已在后台运行：{url}", "hibernut is already running in the background: {url}"));
        if open {
            open_browser(&url);
        }
        return Ok(());
    }
    println!("{}", crate::t!("界面地址：{url}\n（按 Ctrl+C 关闭）", "Open: {url}\n(press Ctrl+C to stop)"));
    serve(paths, cfg.web.port, token, false, if open { Some(url) } else { None })
}

/// `hibernut daemon`: web UI + scheduled backup / sync / archive / prune.
pub fn run_daemon() -> Result<()> {
    let paths = Paths::resolve()?;
    let cfg = Config::load_or_init(&paths)?;
    let token = load_token(&paths)?;
    eprintln!("[{}] hibernut daemon on {}", chrono::Local::now().format("%F %T"), ui_url(cfg.web.port, "…"));
    serve(paths, cfg.web.port, token, true, None)
}

fn serve(paths: Paths, port: u16, token: String, scheduler: bool, open: Option<String>) -> Result<()> {
    // If the index has to be made again, the first scan does that.
    let engine = Engine::open_quick(paths)?;
    let app: Shared = Arc::new(App {
        reader: Mutex::new(engine),
        slow_reader: Mutex::new(None),
        job: Mutex::new(Job::default()),
        scan: Mutex::new(ScanState::default()),
        backfill_running: AtomicBool::new(false),
        index_damaged: AtomicBool::new(false),
        token,
        port,
    });
    kick_scan(&app);
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().build()?;
    rt.block_on(async move {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
            .await
            .with_context(|| crate::t!("端口 {port} 已被占用，可运行 `hibernut settings web-port 7879` 更换端口", "Port {port} is already in use. Switch ports with `hibernut settings web-port 7879`."))?;
        if scheduler {
            let a = app.clone();
            std::thread::spawn(move || scheduler_loop(a));
        }
        if let Some(url) = open {
            open_browser(&url);
        }
        axum::serve(listener, router(app)).await?;
        Ok(())
    })
}

pub fn router(app: Shared) -> Router {
    let api = Router::new()
        .route("/api/ping", get(|| async { "ok" }))
        .route("/api/overview", get(overview))
        .route("/api/usage", get(usage_report))
        .route("/api/usage/requests", get(usage_requests))
        .route("/api/usage/projects", get(usage_projects))
        .route("/api/sessions", get(sessions))
        .route("/api/session/:key", get(session_detail))
        .route("/api/session/:key/transcript", get(transcript))
        .route("/api/session/:key/locate", get(locate_request))
        .route("/api/session/:key/export", get(export_md))
        .route("/api/session/:key/brief", get(brief))
        .route("/api/session/:key/find", get(find_in_transcript))
        .route("/api/session/:key/picture/:message/:n", get(picture))
        .route("/api/job", get(job_status))
        .route("/api/backup", post(start_backup))
        .route("/api/archive", post(start_archive))
        .route("/api/archive/preview", post(archive_preview))
        .route("/api/restore", post(start_restore))
        .route("/api/wake", post(start_wake))
        .route("/api/delete", post(start_delete))
        .route("/api/sync", post(start_sync))
        .route("/api/prune", post(start_prune))
        .route("/api/verify", post(start_verify))
        .route("/api/settings", get(get_settings).post(set_setting))
        .route("/api/destinations", get(list_dest).post(add_dest))
        .route("/api/destinations/:name", delete(remove_dest))
        .route("/api/key", get(get_key))
        .route("/api/reveal", post(reveal))
        .route("/api/volumes", get(volumes))
        .route("/api/update", get(update_status))
        .route("/api/update/check", post(update_check))
        .route("/api/update/install", post(update_install))
        .route("/api/pick-folder", post(pick_folder))
        .route("/api/key/file", get(key_file))
        .route("/api/key/saved", post(key_saved))
        .route("/api/key/passphrase", get(get_passphrase).post(set_passphrase))
        .route("/api/requests", get(list_requests))
        .route("/api/requests/:id/:action", post(decide_request))
        .route("/api/devices", get(devices))
        .route("/api/mcp/install", post(mcp_install))
        .route("/api/mcp/info", get(mcp_info))
        .route("/api/semantic/status", get(semantic_status))
        .route("/api/recall/suggestions", get(recall_suggestions))
        .route("/api/projects", get(projects))
        .route("/api/recall", get(recall_get).post(recall_post))
        .route("/api/semantic/enable", post(start_semantic_enable))
        .route("/api/semantic/backfill", post(start_semantic_backfill))
        .route("/api/semantic/rebuild", post(start_semantic_rebuild))
        .route("/api/semantic/pause", post(set_semantic_pause));
    Router::new()
        .route("/", get(index))
        .route("/app.js", get(|| async { ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8")], APP_JS) }))
        .route("/app.css", get(|| async { ([(header::CONTENT_TYPE, "text/css; charset=utf-8")], APP_CSS) }))
        .merge(api)
        .layer(middleware::from_fn_with_state(app.clone(), guard))
        .with_state(app)
}

fn cookie_token(h: &HeaderMap) -> Option<String> {
    let c = h.get(header::COOKIE)?.to_str().ok()?;
    c.split(';').map(str::trim).find_map(|kv| kv.strip_prefix("hibernut=")).map(str::to_string)
}

async fn guard(AxState(app): AxState<Shared>, req: Request, next: Next) -> Response {
    let h = req.headers();
    let host = h.get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or("");
    let ok_host = host == format!("127.0.0.1:{}", app.port) || host == format!("localhost:{}", app.port);
    if !ok_host {
        return (StatusCode::FORBIDDEN, "bad host").into_response();
    }
    if let Some(origin) = h.get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
        if origin != format!("http://127.0.0.1:{}", app.port) && origin != format!("http://localhost:{}", app.port) {
            return (StatusCode::FORBIDDEN, "bad origin").into_response();
        }
    }
    let path = req.uri().path().to_string();
    let query_token = req.uri().query().and_then(|q| q.split('&').find_map(|kv| kv.strip_prefix("token="))).map(str::to_string);
    if path == "/" {
        if let Some(t) = query_token {
            if t == app.token {
                let mut r = Redirect::to("/").into_response();
                r.headers_mut().insert(
                    header::SET_COOKIE,
                    format!("hibernut={}; HttpOnly; SameSite=Strict; Path=/; Max-Age=31536000", app.token).parse().unwrap(),
                );
                return r;
            }
        }
    }
    let authed = cookie_token(h).as_deref() == Some(app.token.as_str())
        || h.get("x-hibernut-token").and_then(|v| v.to_str().ok()) == Some(app.token.as_str());
    if !authed {
        if path == "/" {
            return (
                StatusCode::UNAUTHORIZED,
                [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
                s(
                    "<p style='font:15px -apple-system,sans-serif;padding:40px'>请在终端运行 <code>hibernut web</code> 打开界面。</p>",
                    "<p style='font:15px -apple-system,sans-serif;padding:40px'>Run <code>hibernut web</code> in a terminal to open hibernut.</p>",
                ),
            )
                .into_response();
        }
        return (StatusCode::UNAUTHORIZED, "unauthorized").into_response();
    }
    let mut r = next.run(req).await;
    r.headers_mut().insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    r.headers_mut().insert("x-frame-options", "DENY".parse().unwrap());
    r
}

async fn index() -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CONTENT_SECURITY_POLICY, "default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:"),
        ],
        INDEX_HTML,
    )
}

// ---------------------------------------------------------------- helpers

/// Status, text, and what kind of error it is where the page acts on that.
struct ApiError(StatusCode, String, Option<&'static str>);
impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let mut body = json!({"error": self.1});
        if let Some(c) = self.2 {
            body["code"] = json!(c);
        }
        (self.0, Json(body)).into_response()
    }
}
impl From<anyhow::Error> for ApiError {
    fn from(e: anyhow::Error) -> Self {
        if let Some(g) = e.downcast_ref::<PathGone>() {
            return ApiError(StatusCode::CONFLICT, json!({"path_gone": g.project}).to_string(), None);
        }
        let old_format = (crate::archive::code_of(&e) == crate::archive::OLD_FORMAT).then_some(crate::archive::OLD_FORMAT);
        ApiError(StatusCode::BAD_REQUEST, crate::archive::plain(&e), KeyError::of(&e).map(KeyError::code).or(old_format))
    }
}
type ApiResult = std::result::Result<Json<Value>, ApiError>;

/// Something that panics fails like anything else: whoever waits for it is told.
fn no_panic<T>(f: impl FnOnce() -> Result<T>) -> Result<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_else(|_| Err(anyhow::anyhow!("{}", s("hibernut 内部出错，这一步没有完成", "Something went wrong inside hibernut, and this didn't finish"))))
}

/// Run what doesn't need the shared engine, or may take long: nobody else waits for it.
async fn aside<F>(f: F) -> ApiResult
where
    F: FnOnce() -> Result<Value> + Send + 'static,
{
    let r = tokio::task::spawn_blocking(f).await.map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string(), None))?;
    Ok(Json(r?))
}

/// Run a read against the shared engine on a blocking thread.
async fn read<F>(app: &Shared, f: F) -> ApiResult
where
    F: FnOnce(&mut Engine) -> Result<Value> + Send + 'static,
{
    Ok(Json(read_any(app, f).await??))
}

/// `read` for an answer that isn't JSON.
async fn read_any<T, F>(app: &Shared, f: F) -> std::result::Result<Result<T>, ApiError>
where
    T: Send + 'static,
    F: FnOnce(&mut Engine) -> Result<T> + Send + 'static,
{
    let app = app.clone();
    let r = tokio::task::spawn_blocking(move || {
        // A panic in one request must not lock every later one out (poisoned mutex).
        let mut e = app.reader.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let r = read_with(&app, &mut e, f);
        drop(e);
        after_read(&app, r)
    });
    r.await.map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string(), None))
}

/// `read_any` for what may have to get a lot from a backup location first: on an
/// engine of its own, so that the rest of the page goes on meanwhile.
async fn read_slowly<T, F>(app: &Shared, f: F) -> std::result::Result<Result<T>, ApiError>
where
    T: Send + 'static,
    F: FnOnce(&mut Engine) -> Result<T> + Send + 'static,
{
    let app = app.clone();
    let r = tokio::task::spawn_blocking(move || {
        let damaged = || app.index_damaged.load(Ordering::SeqCst);
        let paths = app_paths(&app);
        let mut slow = app.slow_reader.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if damaged() {
            return Err(being_rebuilt());
        }
        let e = match slow.take() {
            Some(e) => e,
            None => Engine::open_quick(paths)?,
        };
        let r = read_with(&app, slow.insert(e), f);
        if damaged() || r.0.as_ref().is_err_and(crate::index::is_damaged) {
            *slow = None;
        }
        drop(slow);
        after_read(&app, r)
    });
    r.await.map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string(), None))
}

/// The answer, and whether the index it comes from has yet to be filled.
fn read_with<T>(app: &App, e: &mut Engine, f: impl FnOnce(&mut Engine) -> Result<T>) -> (Result<T>, bool) {
    // Pick up config changes made by the CLI or a finished job.
    if !app.index_damaged.load(Ordering::SeqCst) {
        let _ = e.reload_quick();
    }
    crate::i18n::set(&e.cfg.language);
    let r = f(e);
    // Someone deleted it, or another process has just made a new one.
    (r, e.index.is_new().unwrap_or(false))
}

fn after_read<T>(app: &Shared, (r, new): (Result<T>, bool)) -> Result<T> {
    if new {
        // Not at every request, if it can't be filled.
        kick_scan_after(app, 5_000);
    }
    check_index(app, r)
}

/// Start a long-running job on its own engine; only one at a time.
fn start_job<F>(app: &Shared, kind: &str, f: F) -> ApiResult
where
    F: FnOnce(&mut Engine, &(dyn Fn(&str, usize, usize, &str) + Sync)) -> Result<Value> + Send + 'static,
{
    {
        let mut j = app.job.lock().unwrap();
        if j.running {
            return Err(ApiError(StatusCode::CONFLICT, crate::t!("hibernut 正在{}，请等它结束后再试。", "hibernut is {}. Try again when that is done.", job_label(&j.kind)), None));
        }
        *j = Job { running: true, kind: kind.into(), started: now_ms(), ..Default::default() };
    }
    let archiving = kind == "archive";
    let app2 = app.clone();
    std::thread::spawn(move || {
        let paths = app2.reader.lock().unwrap_or_else(std::sync::PoisonError::into_inner).paths.clone();
        let progress = |stage: &str, done: usize, total: usize, detail: &str| {
            // Which way data goes to a backup location is a detail here.
            let stage = if archiving && matches!(stage, "upload" | "download") { "sync" } else { stage };
            let mut j = app2.job.lock().unwrap();
            j.stage = stage.into();
            j.done = done;
            j.total = total;
            j.detail = detail.into();
        };
        let res = check_index(&app2, no_panic(|| f(&mut Engine::open_at(paths)?, &progress)));
        crate::util::release_memory();
        let mut j = app2.job.lock().unwrap();
        j.running = false;
        j.finished = now_ms();
        // Vectors gave way to this job. Before anyone can see that it is over.
        kick_index(&app2);
        match res {
            Ok(v) => {
                // Automatic work goes on after a step that failed.
                let failed = v["errors"].as_array().into_iter().flatten().filter_map(|e| e["error"].as_str());
                j.error = failed.collect::<Vec<_>>().join("\n");
                j.result = v;
            }
            Err(e) => {
                j.code = KeyError::of(&e).map(KeyError::code).unwrap_or_default().into();
                j.error = match e.downcast_ref::<PathGone>() {
                    Some(g) => json!({"path_gone": g.project}).to_string(),
                    None => crate::archive::plain(&e),
                }
            }
        }
    });
    Ok(Json(json!({"started": kind})))
}

fn job_label(k: &str) -> &'static str {
    match k {
        "backup" => s("备份", "backing up"),
        "archive" => s("归档", "archiving"),
        "delete" => s("删除", "deleting"),
        "restore" => s("恢复", "restoring"),
        "wake" => s("恢复", "restoring"),
        "sync" => s("同步", "syncing"),
        "prune" => s("清理", "cleaning up"),
        "verify" => s("校验", "verifying"),
        "update" => s("更新", "updating"),
        "semantic-enable" => s("启用语义搜索", "enabling semantic search"),
        "semantic-backfill" => s("建立语义索引", "indexing sessions"),
        "semantic-rebuild" => s("重建搜索索引", "rebuilding the search index"),
        "request" => s("处理 AI 的请求", "carrying out an AI request"),
        _ => s("工作", "working"),
    }
}

// --------------------------------------------------------------- handlers

#[derive(Deserialize)]
struct OverviewQ {
    /// `scan=0`: the menu bar, polling while the window may be hidden;
    /// keep its numbers fresh without walking every folder every 5 minutes.
    scan: Option<u8>,
}

async fn overview(AxState(app): AxState<Shared>, Query(q): Query<OverviewQ>) -> ApiResult {
    if q.scan == Some(0) {
        kick_scan_after(&app, 30 * 60_000);
    } else {
        kick_scan(&app);
    }
    let scanning = app.scan.lock().unwrap().clone();
    let app2 = app.clone();
    read(&app, move |e| {
        let o = e.overview()?;
        let mut v = serde_json::to_value(&o)?;
        v["scanning"] = json!(scanning);
        v["lang"] = json!(crate::i18n::code());
        v["powershell"] = json!(agents::Shell::HERE == agents::Shell::PowerShell);
        v["device_id"] = json!(e.cfg.device_id);
        v["store_dir"] = json!(e.paths.store_dir());
        v["scheduler"] = json!(crate::scheduler::status(&e.paths, &e.cfg));
        if let Ok(ms) = build_semantic_status(e, &app2) {
            v["coverage"] = ms["coverage"].clone();
            v["semantic"] = ms;
        }
        Ok(v)
    })
    .await
}

#[derive(Deserialize)]
struct UsageQ {
    /// "today", "7d", "30d", "all"…
    range: Option<String>,
    agent: Option<String>,
    /// One session's key.
    session: Option<String>,
    /// A project folder, exactly as the sessions have it.
    project: Option<String>,
    // Below: only for the list of requests.
    model: Option<String>,
    unpriced: Option<bool>,
    /// "newest" (default), "tokens", "slowest" or "cost"
    sort: Option<String>,
    /// "desc" (default) or "asc"
    dir: Option<String>,
    limit: Option<usize>,
    offset: Option<usize>,
}

fn usage_range(q: &UsageQ) -> Result<Range> {
    let range = q.range.as_deref().unwrap_or("30d");
    Range::parse(range).with_context(|| crate::t!("不认识的时间范围 {range}", "Unknown range {range}"))
}

/// What to count. A tool nobody knows is an error: counting them all instead
/// would show numbers for something other than what was asked.
fn usage_scope(q: &UsageQ) -> Result<Scope<'_>> {
    fn given(v: &Option<String>) -> Option<&str> {
        v.as_deref().filter(|s| !s.is_empty())
    }
    let agent = match given(&q.agent) {
        Some(a) => Some(AgentKind::parse(a).with_context(|| crate::t!("不认识的工具 {a}", "Unknown tool {a}"))?),
        None => None,
    };
    Ok(Scope { agent, session: given(&q.session), project: given(&q.project) })
}

async fn usage_requests(AxState(app): AxState<Shared>, Query(q): Query<UsageQ>) -> ApiResult {
    read(&app, move |e| {
        let scope = usage_scope(&q)?;
        let f = RequestFilter {
            range: Some(usage_range(&q)?),
            agent: scope.agent,
            session: scope.session.map(str::to_string),
            project: scope.project.map(str::to_string),
            model: q.model.clone(),
            unpriced: q.unpriced.unwrap_or(false),
            sort: match q.sort.as_deref() {
                Some("tokens") => Sort::Tokens,
                Some("slowest") => Sort::Slowest,
                Some("cost") => Sort::Cost,
                _ => Sort::Newest,
            },
            asc: q.dir.as_deref() == Some("asc"),
            limit: q.limit.unwrap_or(50).min(500),
            offset: q.offset.unwrap_or(0),
        };
        let (items, total) = usage::requests(&e.index, &f, now_ms())?;
        Ok(json!({"items": items, "total": total}))
    })
    .await
}

async fn usage_report(AxState(app): AxState<Shared>, Query(q): Query<UsageQ>) -> ApiResult {
    kick_scan(&app);
    read(&app, move |e| {
        let mut v = serde_json::to_value(usage::report_on(&e.index, usage_range(&q)?, usage_scope(&q)?, now_ms())?)?;
        v["ready"] = json!(e.usage_ready());
        Ok(v)
    })
    .await
}

/// How much each project used, within the same range and filters.
async fn usage_projects(AxState(app): AxState<Shared>, Query(q): Query<UsageQ>) -> ApiResult {
    read(&app, move |e| Ok(json!({"items": usage::projects(&e.index, usage_range(&q)?, usage_scope(&q)?, now_ms())?}))).await
}

#[derive(Deserialize)]
struct LocateQ {
    /// A request's `ts` (ms).
    ts: i64,
    version: Option<String>,
}

/// Which message of the conversation a request wrote (see `usage::locate`).
async fn locate_request(AxState(app): AxState<Shared>, AxPath(key): AxPath<String>, Query(q): Query<LocateQ>) -> ApiResult {
    read(&app, move |e| {
        let (row, turns) = e.transcript(&key, q.version.as_deref())?;
        let found = usage::locate(row.agent, &turns, &e.index.usage_times(&key)?, q.ts);
        Ok(json!({"message_index": found.map(|f| f.0), "exact": found.is_some_and(|f| f.1), "role": found.map(|f| turns[f.0].role)}))
    })
    .await
}

#[derive(Deserialize)]
struct SessQ {
    agent: Option<String>,
    state: Option<String>,
    q: Option<String>,
    device: Option<String>,
    account: Option<String>,
    /// Exactly this folder, as `/api/projects` has it.
    project: Option<String>,
    limit: Option<usize>,
    offset: Option<usize>,
    sort: Option<String>,
    idle_days: Option<i64>,
    since_days: Option<i64>,
    /// `can_archive=1`: just what archiving old sessions would take now.
    can_archive: Option<u8>,
}

/// The states a filter in the UI stands for (empty: any).
fn states(filter: Option<&str>) -> Vec<State> {
    match filter.map(str::trim) {
        Some("local" | "on_hand" | "active") => vec![State::Local],
        Some("put_away") => vec![State::Archived, State::Moved, State::Gone, State::Remote],
        Some("archived") => vec![State::Archived],
        Some("moved") => vec![State::Moved],
        Some("gone") => vec![State::Gone],
        Some("remote") => vec![State::Remote],
        _ => vec![],
    }
}

async fn projects(AxState(app): AxState<Shared>) -> ApiResult {
    read(&app, move |e| Ok(json!({"projects": e.index.projects()?}))).await
}

async fn sessions(AxState(app): AxState<Shared>, Query(p): Query<SessQ>) -> ApiResult {
    read(&app, move |e| {
        let f = Filter {
            agent: p.agent.as_deref().and_then(AgentKind::parse),
            states: states(p.state.as_deref()),
            device: p.device.filter(|s| !s.is_empty()),
            account: p.account.filter(|s| !s.is_empty()),
            project: p.project.filter(|s| !s.is_empty()),
            query: p.q.clone().filter(|s| !s.trim().is_empty()),
            idle_ms: p.idle_days.map(crate::util::days_ms),
            since_ms: p.since_days.filter(|&d| d > 0).map(|d| now_ms() - crate::util::days_ms(d)),
            limit: Some(p.limit.unwrap_or(100).min(500)),
            offset: p.offset.unwrap_or(0),
            sort_size: p.sort.as_deref() == Some("size"),
        };
        let (rows, total) = if p.can_archive == Some(1) {
            let sel = ArchiveSelect { agent: f.agent, device: f.device, account: f.account, query: f.query, idle_ms: f.idle_ms.or(Some(e.default_idle_ms())), sort_size: f.sort_size, ..Default::default() };
            let picked = e.select_archive(&sel)?;
            (picked.candidates.into_iter().skip(f.offset).take(f.limit.unwrap_or(100)).collect(), picked.total)
        } else {
            let (mut rows, total) = e.index.list_sessions(&f)?;
            e.mark_protected(&mut rows)?;
            (rows, total)
        };
        let items: Vec<Value> = rows
            .into_iter()
            .map(|r| r.masked())
            .map(|r| {
                let mut v = serde_json::to_value(&r).unwrap_or_default();
                v["account_label"] = json!(e.account_label(r.agent, &r.meta));
                v["device_label"] = json!(e.device_label(&r.device));
                v["here"] = json!(r.device == e.cfg.device_id);
                v["is_put_away"] = json!(r.state.is_put_away());
                v["resume"] = json!(e.resume_command(&r.root, &r.session_id, &r.meta.project));
                if let Some(q) = &p.q {
                    if !q.trim().is_empty() {
                        v["snippet"] = json!(e.index.snippet(&r.key, q.trim()).unwrap_or_default());
                    }
                }
                v
            })
            .collect();
        Ok(json!({"total": total, "items": items}))
    })
    .await
}

async fn session_detail(AxState(app): AxState<Shared>, AxPath(key): AxPath<String>) -> ApiResult {
    read(&app, move |e| {
        let mut r = e.index.session(&key)?.context(s("找不到会话", "Session not found"))?.masked();
        e.mark_protected(std::slice::from_mut(&mut r))?;
        let versions = e.index.versions_of(&r.root, &r.session_id, &e.cfg.device_id)?;
        let mut v = serde_json::to_value(&r)?;
        v["account_label"] = json!(e.account_label(r.agent, &r.meta));
        v["device_label"] = json!(e.device_label(&r.device));
        v["here"] = json!(r.device == e.cfg.device_id);
        v["versions"] = serde_json::to_value(versions)?;
        // Nobody should miss the rest because this can't be told.
        v["copies"] = json!(r.state.is_put_away().then(|| e.copies(&r).ok()).flatten());
        let used = usage::report(&e.index, Range::All, None, Some(&key), now_ms())?;
        v["usage"] = json!({"total": used.total, "models": used.models});
        v["resume"] = json!(e.resume_command(&r.root, &r.session_id, &r.meta.project));
        v["project_exists"] = json!(!r.meta.project.is_empty() && std::path::Path::new(&r.meta.project).exists());
        Ok(v)
    })
    .await
}

#[derive(Deserialize)]
struct TrQ {
    version: Option<String>,
    tools: Option<bool>,
    /// Just this message, and all of it.
    message: Option<usize>,
}

/// How much of a message comes with the whole conversation, and how much when
/// it is asked for by itself.
const MESSAGE_CLIP: usize = 20_000;
const ONE_MESSAGE_CLIP: usize = 2_000_000;

async fn transcript(AxState(app): AxState<Shared>, AxPath(key): AxPath<String>, Query(q): Query<TrQ>) -> ApiResult {
    read(&app, move |e| {
        let (row, parsed) = e.conversation(&key, q.version.as_deref())?;
        let from = e.continues_from(&row)?.map(|f| f.masked()).map(|f| json!({"key": f.key, "title": f.meta.title}));
        let messages = parsed.turns;
        let tools = q.tools.unwrap_or(false);
        let hide = e.cfg.ai.mask_secrets;
        let numbers = crate::transcript::turn_numbers(&messages);
        let max = if q.message.is_some() { ONE_MESSAGE_CLIP } else { MESSAGE_CLIP };
        let turns: Vec<Value> = messages
            .iter()
            .enumerate()
            .filter(|(i, t)| q.message.map_or(tools || t.role != crate::transcript::Role::Tool, |m| m == *i))
            .map(|(i, t)| {
                // Masked before it's cut, or part of a secret could be left.
                let all = crate::redact::for_output(&t.text, hide);
                let clipped = all.trim().chars().nth(max).is_some();
                let text = crate::redact::clip(&all, max);
                let mut v = json!({"index": i, "turn": numbers[i], "role": t.role, "text": text, "clipped": clipped, "ts": t.ts});
                if let Some(n) = parsed.pictures.get(&i) {
                    v["pictures"] = json!(n);
                }
                v
            })
            .collect();
        Ok(json!({"turns": turns, "messages_total": messages.len(), "turns_total": numbers.last().copied().unwrap_or(0), "masked": hide, "continues_from": from}))
    })
    .await
}

#[derive(Deserialize)]
struct FindQ {
    version: Option<String>,
    tools: Option<bool>,
    q: String,
}

/// More places than this aren't listed one by one.
const FOUND_MAX: usize = 10_000;

/// Every place a conversation has these words: all of it, also what the page
/// doesn't hold, and masked like there, so that nobody can guess at a secret.
async fn find_in_transcript(AxState(app): AxState<Shared>, AxPath(key): AxPath<String>, Query(q): Query<FindQ>) -> ApiResult {
    use crate::transcript::{find_all, plain, plain_words, Role};
    let found = read_slowly(&app, move |e| {
        let _ = e.bring_here(&key, q.version.as_deref());
        let (_, parsed) = e.conversation(&key, q.version.as_deref())?;
        let tools = q.tools.unwrap_or(false);
        let needle = plain_words(&q.q);
        let (mut matches, mut total, mut hidden, mut cut) = (vec![], 0, 0, 0);
        for (i, t) in parsed.turns.iter().enumerate() {
            let shown = tools || t.role != Role::Tool;
            cut += (shown && parsed.cut.contains(&i)) as usize;
            // Masking takes the longest, so only for messages that may have it.
            if find_all(&plain(&t.text, t.role), &needle).is_empty() {
                continue;
            }
            let text = crate::redact::for_output(&t.text, e.cfg.ai.mask_secrets);
            let mut at = find_all(&plain(text.trim(), t.role), &needle);
            if !shown {
                hidden += at.len();
                continue;
            }
            total += at.len();
            at.truncate(FOUND_MAX.saturating_sub(total - at.len()));
            if !at.is_empty() {
                matches.push(json!({"index": i, "at": at}));
            }
        }
        Ok(json!({"matches": matches, "total": total, "hidden": hidden, "cut": cut}))
    });
    Ok(Json(found.await??))
}

/// A short excerpt to paste into another tool.
async fn brief(AxState(app): AxState<Shared>, AxPath(key): AxPath<String>) -> ApiResult {
    read(&app, move |e| {
        let b = e.brief(&key)?;
        Ok(json!({"text": b.text, "included": b.included, "total": b.total, "shortened": b.shortened}))
    })
    .await
}

#[derive(Deserialize)]
struct PictureQ {
    version: Option<String>,
}

/// One picture of a message, for the page only: nothing can mask what is on it,
/// so neither an export nor an AI gets it.
async fn picture(AxState(app): AxState<Shared>, AxPath((key, message, n)): AxPath<(String, usize, usize)>, Query(q): Query<PictureQ>) -> Response {
    use crate::picture::Refused;
    let r = read_slowly(&app, move |e| {
        let _ = e.bring_here(&key, q.version.as_deref());
        e.picture(&key, q.version.as_deref(), message, n)
    })
    .await;
    let refuse = |status, code, text: &str| ApiError(status, text.into(), Some(code)).into_response();
    let data = match r {
        Ok(Ok(Some(data))) => data,
        Ok(Ok(None)) => return refuse(StatusCode::NOT_FOUND, "not_found", s("会话里没有这张图片", "The session doesn't have this picture")),
        Ok(Err(e)) => return refuse(StatusCode::BAD_REQUEST, crate::archive::code_of(&e), &crate::archive::plain(&e)),
        Err(e) => return e.into_response(),
    };
    match crate::picture::decode(&data) {
        Ok((media, bytes)) => {
            let headers = [(header::CONTENT_TYPE, media), (header::X_CONTENT_TYPE_OPTIONS, "nosniff"), (header::CONTENT_SECURITY_POLICY, "default-src 'none'")];
            (headers, Body::from(bytes)).into_response()
        }
        Err(Refused::TooLarge) => refuse(StatusCode::PAYLOAD_TOO_LARGE, "too_large", s("图片超过 10 MB", "The picture is larger than 10 MB")),
        Err(Refused::Unsupported) => refuse(StatusCode::UNSUPPORTED_MEDIA_TYPE, "unsupported", s("不支持这种图片格式", "This kind of picture can't be shown")),
    }
}

async fn export_md(AxState(app): AxState<Shared>, AxPath(key): AxPath<String>) -> Response {
    let r = read_any(&app, move |e| {
        let (row, parsed) = e.conversation(&key, None)?;
        let md = crate::transcript::to_markdown(&row.meta.title, &parsed.turns, crate::transcript::RenderOpts { tools: false, clip: 0, hide: true, first: 0 });
        let md = crate::transcript::with_note(md, parsed.missing(false));
        let md = crate::transcript::with_note(md, e.continues_text(&row, true));
        Ok((agents::short_id(&row.session_id).to_string(), md))
    })
    .await;
    match r {
        Ok(Ok((id, md))) => (
            [
                (header::CONTENT_TYPE, "text/markdown; charset=utf-8".to_string()),
                (header::CONTENT_DISPOSITION, format!("attachment; filename=\"session-{id}.md\"")),
            ],
            Body::from(md),
        )
            .into_response(),
        Ok(Err(e)) => ApiError::from(e).into_response(),
        Err(e) => e.into_response(),
    }
}

async fn job_status(AxState(app): AxState<Shared>) -> Json<Value> {
    Json(serde_json::to_value(app.job.lock().unwrap().clone()).unwrap_or_default())
}

async fn start_backup(AxState(app): AxState<Shared>) -> ApiResult {
    start_job(&app, "backup", |e, p| {
        e.require_destination()?;
        let rep = e.backup(None, "manual", p)?;
        let sync = if e.cfg.destinations.is_empty() { vec![] } else { e.sync_fully(p)? };
        Ok(json!({"backup": rep, "sync": sync}))
    })
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ArchiveReq {
    keys: Option<Vec<String>>,
    /// `keys` were ticked in the preview: whatever is in use, was just restored
    /// or doesn't qualify any more by now is reported instead of archived.
    batch: bool,
    older_than_days: Option<i64>,
    agent: Option<String>,
    account: Option<String>,
    query: Option<String>,
    project: Option<String>,
    limit: Option<usize>,
    mode: Option<ArchiveMode>,
    /// Every hibernating session (to move them all out).
    hibernated: bool,
}

impl ArchiveReq {
    fn days(&self, e: &Engine) -> i64 {
        self.older_than_days.unwrap_or(e.cfg.old_after_days.max(1) as i64).max(0)
    }

    /// Dry or not, the same request picks the same sessions.
    fn run(&self, e: &mut Engine, mode: ArchiveMode, dry_run: bool, p: Progress) -> Result<ArchiveReport> {
        if self.hibernated && self.keys.is_none() {
            let keys = e.hibernated_keys()?;
            return e.archive(&keys, mode, dry_run, p);
        }
        let some = |s: &Option<String>| s.clone().filter(|s| !s.trim().is_empty());
        let named = self.keys.is_some() && !self.batch;
        let agent = match some(&self.agent) {
            Some(a) => Some(AgentKind::parse(&a).with_context(|| crate::t!("不认识的工具：{a}（可选 claude、codex、agy）", "Unknown tool: {a} (choose claude, codex, or agy)"))?),
            None => None,
        };
        let sel = ArchiveSelect {
            agent,
            account: some(&self.account),
            query: some(&self.query),
            project: some(&self.project),
            idle_ms: self.older_than_days.or((!named).then(|| self.days(e))).map(crate::util::days_ms),
            ids: self.keys.clone(),
            batch: self.batch,
            limit: self.limit,
            ..Default::default()
        };
        // One the user picked just now: no filters, only the safety checks.
        if named && sel.agent.is_none() && sel.account.is_none() && sel.query.is_none() && sel.project.is_none() && sel.idle_ms.is_none() {
            return e.archive(self.keys.as_deref().unwrap_or_default(), mode, dry_run, p);
        }
        e.archive_selected(&sel, mode, dry_run, p)
    }
}

async fn archive_preview(AxState(app): AxState<Shared>, Json(r): Json<ArchiveReq>) -> ApiResult {
    read(&app, move |e| {
        let mode = r.mode.unwrap_or_else(|| e.effective_put_away_mode());
        let plan = r.run(e, mode, true, &crate::engine::no_progress)?;
        let items = e.archive_rows(&plan.archived, mode)?;
        let raw: u64 = items.iter().filter_map(|i| i["size"].as_u64()).sum();
        Ok(json!({
            "sessions": items.len(),
            "keys": plan.archived,
            "items": items,
            "raw": raw,
            "freed": plan.freed,
            "effective_mode": mode,
            "destination": e.archive_place(mode),
            "not_connected": if mode == ArchiveMode::Move { e.not_connected()? } else { vec![] },
            "older_than_days": r.days(e),
            "free_bytes": crate::util::free_space(&e.paths.data_dir),
            "skipped_in_use": plan.skipped_in_use,
            "skipped_grace": plan.skipped_grace,
            "skipped": plan.skipped,
            "ratio_estimate": e.ratio_or_estimate()
        }))
    })
    .await
}

async fn start_archive(AxState(app): AxState<Shared>, Json(r): Json<ArchiveReq>) -> ApiResult {
    // Asked before it starts: the page has to show the recovery key first.
    let r = std::sync::Arc::new(r);
    let ask = r.clone();
    let _ = read(&app, move |e| {
        if !e.cfg.recovery_key_saved {
            let mode = ask.mode.unwrap_or_else(|| e.effective_put_away_mode());
            let plan = ask.run(e, mode, true, &crate::engine::no_progress)?;
            e.check_recovery_key(&plan.archived)?;
        }
        Ok(Value::Null)
    })
    .await?;
    let app2 = app.clone();
    start_job(&app, "archive", move |e, p| {
        let mode = r.mode.unwrap_or_else(|| e.effective_put_away_mode());
        app2.job.lock().unwrap().steps = match mode {
            // It has to be in the backup location before the original goes.
            ArchiveMode::Move => vec!["scan", "backup", "sync", "verify", "archive"],
            ArchiveMode::Keep if e.cfg.destinations.is_empty() => vec!["scan", "backup", "verify", "archive"],
            ArchiveMode::Keep => vec!["scan", "backup", "verify", "archive", "sync"],
        };
        let rep = r.run(e, mode, false, p)?;
        let mut v = serde_json::to_value(rep)?;
        // What was archived stays archived, also if this fails.
        (v["sync"], v["sync_error"]) = match if e.cfg.destinations.is_empty() { Ok(vec![]) } else { e.sync(p) } {
            Ok(reps) => {
                let bad = crate::archive::sync_problems(&reps);
                (json!(reps), if bad.is_empty() { Value::Null } else { json!(bad.join("\n")) })
            }
            Err(e) => (json!([]), json!(format!("{e:#}"))),
        };
        Ok(v)
    })
}

#[derive(Deserialize)]
struct DeleteReq {
    keys: Vec<String>,
}

async fn start_delete(AxState(app): AxState<Shared>, Json(r): Json<DeleteReq>) -> ApiResult {
    start_job(&app, "delete", move |e, p| Ok(serde_json::to_value(e.delete(&r.keys, p)?)?))
}

#[derive(Deserialize)]
struct RestoreReq {
    key: String,
    version: Option<String>,
    as_new: Option<bool>,
    project_dir: Option<String>,
    force: Option<bool>,
}

async fn start_restore(AxState(app): AxState<Shared>, Json(r): Json<RestoreReq>) -> ApiResult {
    start_job(&app, "restore", move |e, p| {
        p("restore", 0, 1, &r.key);
        let opts = RestoreOpts { snapshot: r.version, project_dir: r.project_dir, as_new: r.as_new.unwrap_or(false), force: r.force.unwrap_or(false), ..Default::default() };
        let rep = e.restore(&r.key, &opts)?;
        p("restore", 1, 1, &r.key);
        Ok(serde_json::to_value(rep)?)
    })
}

#[derive(Deserialize)]
struct WakeReq {
    key: String,
    project_dir: Option<String>,
    force: Option<bool>,
}

async fn start_wake(AxState(app): AxState<Shared>, Json(r): Json<WakeReq>) -> ApiResult {
    start_job(&app, "wake", move |e, p| {
        p("restore", 0, 1, &r.key);
        let rep = e.wake(&r.key, r.project_dir.as_deref(), r.force.unwrap_or(false))?;
        p("restore", 1, 1, &r.key);
        Ok(serde_json::to_value(rep)?)
    })
}

async fn start_sync(AxState(app): AxState<Shared>) -> ApiResult {
    start_job(&app, "sync", |e, p| Ok(serde_json::to_value(e.sync_fully(p)?)?))
}

async fn start_prune(AxState(app): AxState<Shared>) -> ApiResult {
    start_job(&app, "prune", |e, p| {
        let rep = e.prune(false, p)?;
        if !e.cfg.destinations.is_empty() {
            let _ = e.sync(p);
        }
        Ok(serde_json::to_value(rep)?)
    })
}

async fn start_verify(AxState(app): AxState<Shared>) -> ApiResult {
    start_job(&app, "verify", |e, p| Ok(serde_json::to_value(e.verify(true, p)?)?))
}

async fn get_settings(AxState(app): AxState<Shared>) -> ApiResult {
    read(&app, |e| {
        let mut v = serde_json::to_value(&e.cfg)?;
        // Never send secrets to the page.
        if let Some(ds) = v.get_mut("destinations").and_then(|d| d.as_array_mut()) {
            for d in ds {
                for k in ["password", "secret_access_key", "refresh_token", "client_secret"] {
                    if d.get(k).is_some() {
                        d[k] = json!("••••");
                    }
                }
            }
        }
        v["paths"] = json!({"config": e.paths.config_file, "data": e.paths.data_dir});
        let unread = e.unread();
        v["unread"] = json!(unread);
        v["claude_cleanup"] = json!(e.claude_cleanup());
        v["roots"] = json!(e.roots().iter().map(|r| json!({"label": r.label, "agent": r.agent, "path": r.path, "exists": r.path.exists() || unread.iter().any(|u| u.label == r.label)})).collect::<Vec<_>>());
        v["effective_put_away_mode"] = json!(e.effective_put_away_mode());
        v["onboarding_needed"] = json!(e.cfg.onboarding_pending());
        v["scheduler"] = json!(crate::scheduler::status(&e.paths, &e.cfg));
        Ok(v)
    })
    .await
}

#[derive(Deserialize)]
struct SetReq {
    key: String,
    value: Value,
}

async fn set_setting(AxState(app): AxState<Shared>, Json(r): Json<SetReq>) -> ApiResult {
    read(&app, move |e| {
        e.cfg.set_value(&r.key, &r.value)?;
        e.save_config()?;
        Ok(json!({"ok": true}))
    })
    .await
}

async fn list_dest(AxState(app): AxState<Shared>) -> ApiResult {
    read(&app, |e| Ok(serde_json::to_value(e.overview()?.destinations)?)).await
}

#[derive(Deserialize)]
struct DestReq {
    #[serde(rename = "type")]
    kind: String,
    name: Option<String>,
    path: Option<String>,
    endpoint: Option<String>,
    username: Option<String>,
    password: Option<String>,
    bucket: Option<String>,
    region: Option<String>,
    access_key_id: Option<String>,
    secret_access_key: Option<String>,
    root: Option<String>,
    /// The backup passphrase: a new one, or that of the backups there. Only
    /// needed if the answer without it says so (`KeyError`).
    passphrase: Option<String>,
}

async fn add_dest(AxState(app): AxState<Shared>, Json(r): Json<DestReq>) -> ApiResult {
    let paths = app_paths(&app);
    aside(move || {
        let e = &mut Engine::open_at(paths)?;
        let v = |o: &Option<String>| o.clone().unwrap_or_default();
        let (default_name, kind) = match r.kind.as_str() {
            "folder" => {
                let p = std::path::PathBuf::from(v(&r.path));
                anyhow::ensure!(p.is_absolute(), "{}", s("请填写完整的文件夹路径", "Enter the folder's full path"));
                (p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or(s("文件夹", "Folder").into()), DestinationKind::Folder { path: p })
            }
            "webdav" => (
                "WebDAV".into(),
                DestinationKind::Webdav { endpoint: v(&r.endpoint), username: v(&r.username), password: v(&r.password), root: v(&r.root) },
            ),
            "s3" => (
                s("对象存储", "S3").into(),
                DestinationKind::S3 {
                    endpoint: v(&r.endpoint),
                    bucket: v(&r.bucket),
                    region: v(&r.region),
                    access_key_id: v(&r.access_key_id),
                    secret_access_key: v(&r.secret_access_key),
                    root: v(&r.root),
                },
            ),
            "gdrive" => anyhow::bail!(
                "{}",
                s(
                    "Google Drive 目前请在终端添加：hibernut dest add gdrive --client-id … --client-secret …",
                    "For now, add Google Drive in a terminal: hibernut dest add gdrive --client-id … --client-secret …"
                )
            ),
            k => anyhow::bail!("{}", crate::t!("不支持的类型 {k}（可选 folder / webdav / s3 / gdrive）", "Unsupported type {k} (choose folder / webdav / s3 / gdrive)")),
        };
        let name = r.name.clone().filter(|n| !n.trim().is_empty()).unwrap_or(default_name);
        anyhow::ensure!(
            !e.cfg.destinations.iter().any(|d| d.name == name),
            "{}",
            crate::t!("已有叫 {name} 的备份位置，请换个名字", "Backup location {name} already exists. Pick another name.")
        );
        let joined = e.add_destination(Destination { name: name.clone(), kind }, r.passphrase.as_deref())?;
        Ok(json!({"ok": true, "name": name, "joined": joined}))
    })
    .await
}

async fn remove_dest(AxState(app): AxState<Shared>, AxPath(name): AxPath<String>) -> ApiResult {
    read(&app, move |e| {
        e.remove_destination(&name)?;
        Ok(json!({"ok": true}))
    })
    .await
}

async fn get_key(AxState(app): AxState<Shared>) -> ApiResult {
    read(&app, |e| Ok(json!({"key": crate::crypto::pretty_recovery_key(&e.store.keys().recovery_key()), "saved": e.cfg.recovery_key_saved})))
        .await
}

/// The recovery key as a file, the same as `key export` writes. Having got it
/// is no proof that it was kept, so it doesn't count as saved.
async fn key_file(AxState(app): AxState<Shared>) -> impl IntoResponse {
    let key = read(&app, |e| Ok(json!(format!("{}\n", e.store.keys().recovery_key())))).await?;
    let headers = [(header::CONTENT_TYPE, "text/plain; charset=utf-8"), (header::CONTENT_DISPOSITION, "attachment; filename=\"hibernut-recovery-key.txt\"")];
    std::result::Result::<_, ApiError>::Ok((headers, key.0.as_str().unwrap_or_default().to_string()))
}

async fn key_saved(AxState(app): AxState<Shared>) -> ApiResult {
    read(&app, |e| {
        e.confirm_recovery_key()?;
        Ok(json!({"ok": true}))
    })
    .await
}

async fn get_passphrase(AxState(app): AxState<Shared>) -> ApiResult {
    read(&app, |e| Ok(json!({"set": e.passphrase_set()}))).await
}

#[derive(Deserialize)]
struct PassphraseReq {
    passphrase: String,
}

/// Set or change it. On an engine of its own: a location that doesn't answer
/// would hold up every other request.
async fn set_passphrase(AxState(app): AxState<Shared>, Json(r): Json<PassphraseReq>) -> ApiResult {
    let paths = app_paths(&app);
    aside(move || {
        let rep = Engine::open_at(paths)?.set_passphrase(&r.passphrase)?;
        Ok(json!({"ok": rep.iter().all(|d| d.error.is_none()), "destinations": rep}))
    })
    .await
}

async fn list_requests(AxState(app): AxState<Shared>) -> ApiResult {
    read(&app, |e| Ok(serde_json::to_value(e.index.requests(false)?)?)).await
}

async fn decide_request(AxState(app): AxState<Shared>, AxPath((id, action)): AxPath<(String, String)>) -> ApiResult {
    if action == "deny" {
        // One that is being carried out can't be taken back any more.
        if app.job.lock().is_ok_and(|j| j.running && j.kind == "request") {
            return Err(ApiError(StatusCode::CONFLICT, crate::t!("hibernut 正在{}，请等它结束后再试。", "hibernut is {}. Try again when that is done.", job_label("request")), None));
        }
        return read(&app, move |e| {
            crate::mcp::deny_request(e, &id)?;
            Ok(json!({"ok": true}))
        })
        .await;
    }
    if action != "approve" {
        return Err(ApiError(StatusCode::NOT_FOUND, s("没有这个操作", "No such action").into(), None));
    }
    let ask = id.clone();
    let _ = read(&app, move |e| crate::mcp::check_recovery_key(e, &ask).map(|()| Value::Null)).await?;
    start_job(&app, "request", move |e, _| Ok(json!({"result": crate::mcp::execute_request(e, &id)?})))
}

async fn devices(AxState(app): AxState<Shared>) -> ApiResult {
    read(&app, |e| {
        let me = e.cfg.device_id.clone();
        Ok(json!(e
            .index
            .devices()?
            .into_iter()
            .map(|(id, name, os, updated, n)| json!({"id": id, "name": name, "os": os, "updated": updated, "sessions": n, "me": id == me}))
            .collect::<Vec<_>>()))
    })
    .await
}

#[derive(Deserialize)]
struct McpReq {
    targets: Vec<String>,
}

async fn mcp_install(Json(r): Json<McpReq>) -> ApiResult {
    // It runs the tool's own program.
    aside(move || Ok(json!({"results": crate::mcp::install(&r.targets, false)?}))).await
}

/// What the page needs to explain the connection, and to add it by hand.
async fn mcp_info(AxState(app): AxState<Shared>) -> ApiResult {
    read(&app, |_| crate::mcp::info()).await
}

// ------------------------------------------------------------------ semantic search

fn build_semantic_status(e: &Engine, app: &App) -> Result<Value> {
    let st = e.semantic_status()?;
    let job_running = {
        let j = app.job.lock().unwrap();
        j.running && j.kind.starts_with("semantic-")
    };
    let backfill_running = app.backfill_running.load(Ordering::Relaxed) || job_running;
    let mut v = serde_json::to_value(&st)?;
    v["indexed_chunks"] = json!(st.total_chunks);
    v["backfill_running"] = json!(backfill_running);
    Ok(v)
}

async fn semantic_status(AxState(app): AxState<Shared>) -> ApiResult {
    let app2 = app.clone();
    read(&app, move |e| build_semantic_status(e, &app2)).await
}

async fn recall_suggestions(AxState(app): AxState<Shared>) -> ApiResult {
    let paths = app.reader.lock().unwrap_or_else(std::sync::PoisonError::into_inner).paths.clone();
    // Trying them takes a few searches: with its own engine, so that nothing
    // else waits for it.
    let r = tokio::task::spawn_blocking(move || -> Result<Value> {
        let e = Engine::open_at(paths)?;
        Ok(json!({"suggestions": crate::recall::suggestions(&e)?, "coverage": crate::recall::engine_coverage(&e)?}))
    })
    .await;
    Ok(Json(r.map_err(anyhow::Error::from)??))
}

#[derive(Debug, Default, Deserialize)]
struct RecallReq {
    #[serde(default, alias = "q")]
    query: String,
    agent: Option<String>,
    project: Option<String>,
    /// A computer's id, as in `/api/devices`.
    device: Option<String>,
    state: Option<String>,
    since: Option<String>,
    since_days: Option<i64>,
    limit: Option<usize>,
    neighbors: Option<usize>,
}

async fn recall_get(AxState(app): AxState<Shared>, Query(req): Query<RecallReq>) -> ApiResult {
    recall(app, req).await
}

async fn recall_post(
    AxState(app): AxState<Shared>,
    Query(qreq): Query<RecallReq>,
    body: std::result::Result<Json<RecallReq>, axum::extract::rejection::JsonRejection>,
) -> ApiResult {
    let req = match body {
        Ok(Json(mut b)) => {
            if b.query.trim().is_empty() {
                b.query = qreq.query;
            }
            if b.agent.is_none() {
                b.agent = qreq.agent;
            }
            if b.project.is_none() {
                b.project = qreq.project;
            }
            if b.device.is_none() {
                b.device = qreq.device;
            }
            if b.state.is_none() {
                b.state = qreq.state;
            }
            if b.since.is_none() {
                b.since = qreq.since;
            }
            if b.since_days.is_none() {
                b.since_days = qreq.since_days;
            }
            if b.limit.is_none() {
                b.limit = qreq.limit;
            }
            if b.neighbors.is_none() {
                b.neighbors = qreq.neighbors;
            }
            b
        }
        Err(_) => qreq,
    };
    recall(app, req).await
}

async fn recall(app: Shared, req: RecallReq) -> ApiResult {
    kick_scan(&app);
    let app2 = app.clone();
    read(&app, move |e| {
        let q = req.query.trim();
        anyhow::ensure!(!q.is_empty(), "{}", s("请输入要搜索的问题或关键词", "Enter a question or keywords to search for"));
        let agent = match req.agent.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(raw) => Some(
                AgentKind::parse(raw)
                    .with_context(|| crate::t!("不认识的工具 {raw}（可选 claude / codex / agy）", "Unknown tool {raw} (choose claude / codex / agy)"))?,
            ),
            None => None,
        };
        let since_ms = if let Some(days) = req.since_days.filter(|&d| d > 0) {
            Some(now_ms() - crate::util::days_ms(days))
        } else if let Some(raw) = req.since.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            match raw.to_ascii_lowercase().as_str() {
                "all" => None,
                "today" => Some(now_ms() - 86_400_000),
                _ => Some(now_ms() - crate::util::parse_duration_ms(raw)?),
            }
        } else {
            None
        };
        let rq = crate::recall::RecallQuery {
            query: q.to_string(),
            agent,
            project: None,
            project_exact: req.project.filter(|s| !s.is_empty()),
            device: req.device.filter(|s| !s.is_empty()),
            states: states(req.state.as_deref()),
            since_ms,
            limit: req.limit.unwrap_or(8).clamp(1, 50),
            neighbors: req.neighbors.unwrap_or(1).min(3),
        };
        let res = e.recall(&rq)?;
        if !res.coverage.complete {
            kick_index(&app2);
        }
        let mut v = serde_json::to_value(&res)?;
        v["took_ms"] = json!(res.elapsed_ms);
        v["total"] = json!(res.hits.len());
        let ids = e.short_ids()?;
        if let Some(arr) = v.get_mut("hits").and_then(Value::as_array_mut) {
            for (item, hit) in arr.iter_mut().zip(res.hits.iter()) {
                item["short_id"] = json!(ids.of(&hit.session_id));
                item["agent_name"] = json!(hit.agent.name());
            }
        }
        Ok(v)
    })
    .await
}

async fn start_semantic_enable(AxState(app): AxState<Shared>) -> ApiResult {
    start_job(&app, "semantic-enable", |e, p| {
        let _ = e.index.kv_remove(crate::recall::PAUSED);
        let dl = e.semantic_download_model(p)?;
        let _ = e.scan(p);
        let bf = crate::recall::read_texts(e, p)?;
        if !e.cfg.destinations.is_empty() {
            let _ = e.sync(p);
        }
        Ok(json!({"download": dl, "backfill": bf, "indexed_sessions": bf.indexed_sessions}))
    })
}

async fn start_semantic_backfill(AxState(app): AxState<Shared>) -> ApiResult {
    start_job(&app, "semantic-backfill", move |e, p| {
        let _ = e.index.kv_remove(crate::recall::PAUSED);
        let _ = e.scan(p);
        let rep = crate::recall::read_texts(e, p)?;
        if !e.cfg.destinations.is_empty() && rep.packs_written > 0 {
            let _ = e.sync(p);
        }
        Ok(serde_json::to_value(rep)?)
    })
}

async fn start_semantic_rebuild(AxState(app): AxState<Shared>) -> ApiResult {
    start_job(&app, "semantic-rebuild", |e, p| {
        let _ = e.index.kv_remove(crate::recall::PAUSED);
        let _ = e.scan(p);
        let rep = crate::recall::rebuild(e, false, p)?;
        if !e.cfg.destinations.is_empty() && rep.packs_written > 0 {
            let _ = e.sync(p);
        }
        Ok(serde_json::to_value(rep)?)
    })
}

#[derive(Deserialize)]
struct SemanticPauseReq {
    paused: bool,
}

async fn set_semantic_pause(AxState(app): AxState<Shared>, Json(r): Json<SemanticPauseReq>) -> ApiResult {
    let app2 = app.clone();
    read(&app, move |e| {
        if r.paused {
            e.index.kv_set(crate::recall::PAUSED, "1")?;
        } else {
            e.index.kv_remove(crate::recall::PAUSED)?;
            // Go on now, not at the next scan.
            kick_index(&app2);
        }
        Ok(json!({"ok": true, "paused": r.paused}))
    })
    .await
}

// -------------------------------------------------------------- scheduler

/// How often the scheduler looks whether something is due.
const TICK: std::time::Duration = std::time::Duration::from_secs(30);

fn scheduler_loop(app: Shared) {
    use crate::scheduler::{self, Heartbeat};
    let paths = app.reader.lock().unwrap_or_else(std::sync::PoisonError::into_inner).paths.clone();
    let mut last_backup = 0i64;
    let mut last_prune = 0i64;
    let soon = || now_ms() + TICK.as_millis() as i64;
    let mut hb = Heartbeat { working: false, reason: String::new(), next_check: soon(), ..Heartbeat::load(&paths) };
    hb.beat(&paths);
    loop {
        std::thread::sleep(TICK);
        hb.beat(&paths);
        let Ok(cfg) = Config::load_or_init(&paths) else { continue };
        if cfg.check_updates && crate::update::due(&paths) {
            crate::update::check(&paths);
        }
        if !cfg.paused {
            kick_index(&app);
        }
        hb.next_check = (last_backup + cfg.backup_interval_min.max(1) as i64 * 60_000).max(soon());
        let has_backup_work = cfg.auto_backup && !cfg.destinations.is_empty();
        if cfg.paused || !scheduler::has_work(&cfg) {
            hb.beat(&paths);
            continue;
        }
        if (0..cfg.backup_interval_min.max(1) as i64 * 60_000).contains(&(now_ms() - last_backup)) {
            hb.beat(&paths);
            continue;
        }
        let do_prune = !(0..=86_400_000).contains(&(now_ms() - last_prune));
        let job_kind = if has_backup_work { "backup" } else { "archive" };
        let busy = app.job.lock().unwrap().running || app.scan.lock().unwrap().running;
        // Its own way to get the result: once it's done, `app.job` may soon
        // hold what the user started next.
        let (send, result) = std::sync::mpsc::channel();
        let started = !busy
            && start_job(&app, job_kind, move |e, p| {
                // Scheduled work shouldn't make the machine feel slow.
                crate::util::background_thread();
                let r = e.run_scheduled(do_prune, p);
                let _ = send.send(match &r {
                    Ok(v) => (v.clone(), String::new()),
                    Err(e) => (Value::Null, format!("{e:#}")),
                });
                r
            })
            .is_ok();
        if !started {
            // Not skipped until the next round: it's still due.
            hb.reason = scheduler::WAITING_FOR_JOB.into();
            hb.beat(&paths);
            continue;
        }
        last_backup = now_ms();
        if do_prune {
            last_prune = now_ms();
        }
        hb.reason.clear();
        hb.working = true;
        hb.next_check = last_backup + cfg.backup_interval_min.max(1) as i64 * 60_000;
        hb.beat(&paths);
        // Wait for it so the log line has the result.
        let (result, error) = loop {
            match result.recv_timeout(std::time::Duration::from_secs(20)) {
                Ok(r) => break r,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => hb.beat(&paths),
                // It never came to `run_scheduled`; the job says why in a moment.
                Err(_) => {
                    std::thread::sleep(std::time::Duration::from_secs(2));
                    let why = Some(app.job.lock().unwrap().error.clone()).filter(|e| !e.is_empty());
                    break (Value::Null, why.unwrap_or_else(|| s("没能完成", "Didn't finish").into()));
                }
            }
        };
        // It has just looked at every session: the page needn't do the same again.
        if looked_at_all(&result) {
            let mut s = app.scan.lock().unwrap();
            s.last = s.last.max(last_backup);
        }
        hb.finished(&result, &error);
        hb.beat(&paths);
        eprintln!("[{}] {}", chrono::Local::now().format("%F %T"), scheduled_summary(&result, &error));
    }
}

/// Whether a round of `Engine::run_scheduled` came to look at every session.
fn looked_at_all(result: &Value) -> bool {
    let failed = |step: &str| result["errors"].as_array().is_some_and(|all| all.iter().any(|e| e["step"] == step));
    result.is_object() && result["paused"].is_null() && !failed("scan") && !failed("backup")
}

/// The daemon's log line about a finished round.
fn scheduled_summary(result: &Value, error: &str) -> String {
    let mut parts = vec![];
    if let Some(b) = result.get("backup") {
        parts.push(format!("{} snapshots, {} new", b["snapshots"], crate::util::human_bytes(b["new_bytes"].as_u64().unwrap_or(0))));
    }
    if let Some(a) = result.get("archive") {
        let n = |k: &str| a[k].as_array().map(Vec::len).unwrap_or(0);
        parts.push(format!("archived {} sessions, {} freed", n("archived"), crate::util::human_bytes(a["freed"].as_u64().unwrap_or(0))));
        for f in a["failed"].as_array().into_iter().flatten() {
            parts.push(format!("not archived ({}): {}", f["code"].as_str().unwrap_or_default(), f["key"].as_str().unwrap_or_default()));
        }
    }
    if let Some(why) = result["archive_skipped"].as_str() {
        parts.push(format!("archive skipped ({why})"));
    }
    let bad = crate::scheduler::problems(result, error);
    let head = if bad.is_empty() { "scheduled ok" } else { "scheduled with problems" };
    parts.extend(bad.into_iter().map(|b| format!("error: {b}")));
    if parts.is_empty() {
        return head.to_string();
    }
    format!("{head}: {}", parts.join("; "))
}

// ------------------------------------------------------- Google Drive OAuth

/// Loopback OAuth for Google Drive with the user's own OAuth client.
/// Returns a refresh token. Scope: only files hibernut itself creates.
#[cfg(feature = "remote")]
pub fn google_oauth(client_id: &str, client_secret: &str) -> Result<String> {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    let redirect = format!("http://127.0.0.1:{port}");
    let state = hex::encode(rand::random::<[u8; 12]>());
    let verifier = hex::encode(rand::random::<[u8; 32]>());
    let challenge = base64_url_nopad(&sha256(verifier.as_bytes()));
    let url = format!(
        "https://accounts.google.com/o/oauth2/v2/auth?client_id={}&redirect_uri={}&response_type=code&scope={}&access_type=offline&prompt=consent&state={}&code_challenge={}&code_challenge_method=S256",
        urlenc(client_id),
        urlenc(&redirect),
        urlenc("https://www.googleapis.com/auth/drive.file"),
        state,
        challenge
    );
    println!("{}", crate::t!("请在浏览器登录 Google，允许 hibernut 访问它自己创建的文件：\n{url}", "Open this link in your browser to sign in to Google and let hibernut access its own files:\n{url}"));
    open_browser(&url);
    let (mut stream, _) = listener.accept()?;
    let mut line = String::new();
    BufReader::new(&stream).read_line(&mut line)?;
    let path = line.split_whitespace().nth(1).unwrap_or("");
    let params: HashMap<String, String> = path
        .split_once('?')
        .map(|(_, q)| q.split('&').filter_map(|kv| kv.split_once('=')).map(|(k, v)| (k.to_string(), urldec(v))).collect())
        .unwrap_or_default();
    let ok = params.get("state") == Some(&state) && params.contains_key("code");
    let body = if ok {
        s("已连接 Google Drive，可以关闭这个页面。", "Google Drive is connected. You can close this page.")
    } else {
        s("授权失败，请回到终端重试。", "Authorization failed. Go back to the terminal and try again.")
    };
    let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nConnection: close\r\n\r\n<p style='font:16px sans-serif;padding:40px'>{body}</p>");
    anyhow::ensure!(ok, "{}", s("授权被取消或无效", "Authorization was cancelled or invalid"));
    let code = &params["code"];
    let token_url = "https://oauth2.googleapis.com/token";
    let client = crate::net::blocking(token_url)?.build()?;
    let resp: Value = client
        .post(token_url)
        .form(&[
            ("code", code.as_str()),
            ("client_id", client_id),
            ("client_secret", client_secret),
            ("redirect_uri", redirect.as_str()),
            ("grant_type", "authorization_code"),
            ("code_verifier", verifier.as_str()),
        ])
        .send()
        .context(crate::t!("连不上 Google，请检查网络（{}）", "Couldn't reach Google. Check your connection ({}).", crate::net::proxy_hint()))?
        .json()?;
    resp["refresh_token"].as_str().map(str::to_string).with_context(|| crate::t!("Google 没有返回 refresh token，请重新授权再试：{}", "Google didn't return a refresh token. Re-authorize and retry: {}", resp["error_description"].as_str().unwrap_or("")))
}

#[cfg(not(feature = "remote"))]
pub fn google_oauth(_: &str, _: &str) -> Result<String> {
    anyhow::bail!("{}", s("这个版本不支持云端备份，请改用本地文件夹或安装完整版", "No cloud support in this build. Use a local folder or install a full build."))
}

#[cfg(feature = "remote")]
fn sha256(data: &[u8]) -> Vec<u8> {
    // Small self-contained SHA-256 (for PKCE only).
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01,
        0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc,
        0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147,
        0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08,
        0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208,
        0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    let mut msg = data.to_vec();
    let bitlen = (data.len() as u64) * 8;
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bitlen.to_be_bytes());
    for block in msg.chunks(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([block[i * 4], block[i * 4 + 1], block[i * 4 + 2], block[i * 4 + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let mut v = h;
        for i in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let ch = (v[4] & v[5]) ^ (!v[4] & v[6]);
            let t1 = v[7].wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let maj = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
            let t2 = s0.wrapping_add(maj);
            v = [t1.wrapping_add(t2), v[0], v[1], v[2], v[3].wrapping_add(t1), v[4], v[5], v[6]];
        }
        for i in 0..8 {
            h[i] = h[i].wrapping_add(v[i]);
        }
    }
    h.iter().flat_map(|x| x.to_be_bytes()).collect()
}

#[cfg(feature = "remote")]
fn base64_url_nopad(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        let chars = [(n >> 18) & 63, (n >> 12) & 63, (n >> 6) & 63, n & 63];
        for (i, ch) in chars.iter().enumerate() {
            if i <= c.len() {
                out.push(T[*ch as usize] as char);
            }
        }
    }
    out
}

fn urlenc(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn urldec(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = vec![];
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(if b[i] == b'+' { b' ' } else { b[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[derive(Deserialize)]
struct RevealReq {
    what: String,
}

/// Open one of hibernut's own folders in the file manager. Only fixed
/// folders, never a path from the page.
async fn reveal(AxState(app): AxState<Shared>, Json(r): Json<RevealReq>) -> ApiResult {
    read(&app, move |e| {
        let p = match r.what.as_str() {
            "store" => e.paths.store_dir(),
            "data" => e.paths.data_dir.clone(),
            _ => anyhow::bail!("unknown folder"),
        };
        crate::util::private_dir(&p)?;
        crate::util::open_folder(&p);
        Ok(json!({"ok": true}))
    })
    .await
}

async fn volumes() -> ApiResult {
    let v = tokio::task::spawn_blocking(crate::util::backup_volumes).await.map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string(), None))?;
    Ok(Json(json!(v.into_iter().map(|(name, path)| json!({"name": name, "path": path})).collect::<Vec<_>>())))
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct PickReq {
    /// For a session whose project folder has moved, not for a backup location.
    project: bool,
}

/// The system folder picker. Runs without holding the engine, since the
/// dialog stays open as long as you like.
async fn pick_folder(body: std::result::Result<Json<PickReq>, axum::extract::rejection::JsonRejection>) -> ApiResult {
    let project = body.is_ok_and(|Json(b)| b.project);
    let prompt = if project { s("选择项目文件夹", "Choose the project folder") } else { s("选择备份位置", "Choose a backup location") }.to_string();
    let p = tokio::task::spawn_blocking(move || crate::util::pick_folder(&prompt)).await.map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string(), None))?;
    Ok(Json(json!({"path": p})))
}

// ----------------------------------------------------------------- update

static UPDATE_CHECKING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn app_paths(app: &Shared) -> Paths {
    app.reader.lock().unwrap_or_else(std::sync::PoisonError::into_inner).paths.clone()
}

/// What we know; starts a check in the background when one is due.
async fn update_status(AxState(app): AxState<Shared>) -> ApiResult {
    let paths = app_paths(&app);
    let enabled = Config::load_or_init(&paths).map(|c| c.check_updates).unwrap_or(true);
    if enabled && crate::update::due(&paths) && !UPDATE_CHECKING.swap(true, std::sync::atomic::Ordering::SeqCst) {
        let p = paths.clone();
        std::thread::spawn(move || {
            crate::update::check(&p);
            UPDATE_CHECKING.store(false, std::sync::atomic::Ordering::SeqCst);
        });
    }
    let mut v = serde_json::to_value(crate::update::cached(&paths)).map_err(anyhow::Error::from)?;
    v["checking"] = json!(UPDATE_CHECKING.load(std::sync::atomic::Ordering::SeqCst));
    Ok(Json(v))
}

async fn update_check(AxState(app): AxState<Shared>) -> ApiResult {
    let paths = app_paths(&app);
    let st = tokio::task::spawn_blocking(move || crate::update::check(&paths)).await.map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string(), None))?;
    Ok(Json(serde_json::to_value(st).map_err(anyhow::Error::from)?))
}

async fn update_install(AxState(app): AxState<Shared>) -> ApiResult {
    start_job(&app, "update", move |e, p| {
        let paths = e.paths.clone();
        let done = crate::update::install(&paths, &|d, t| p("download", (d >> 10) as usize, (t >> 10) as usize, ""))?;
        if done.kind != "cli" {
            // Let the page read the result, then make way for the new version:
            // the app reopens by itself, and a service manager restarts a
            // daemon that exits non-zero.
            std::thread::spawn(|| {
                std::thread::sleep(std::time::Duration::from_millis(1500));
                std::process::exit(75);
            });
        }
        Ok(serde_json::to_value(done)?)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::PutAwayMode;
    use std::io::{Read, Write};

    /// What is asked twice a minute: the text of all sessions isn't read for it.
    #[test]
    fn vectors_are_missed_without_reading_the_text() {
        let (tmp, app) = test_app(0);
        let embedder = crate::recall::ScopedTestEmbedder::new(tmp.path(), false, tmp.path().join("no-models"));
        let file = tmp.path().join("claude/projects/-w-app/5b0c2d11-1111-4222-8333-944455556666.jsonl");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, json!({"type":"user","cwd":"/w/app","message":{"role":"user","content":"Where does the lantern hang?"}}).to_string() + "\n").unwrap();
        let mut e = app.reader.lock().unwrap();
        e.scan(&crate::engine::no_progress).unwrap();
        assert!(!lacks_vectors(&e).unwrap(), "there is no model");
        embedder.set_test_embedder(true, tmp.path().join("no-models"));
        assert!(lacks_vectors(&e).unwrap());
        e.semantic_backfill(None, &crate::engine::no_progress).unwrap();
        assert!(!lacks_vectors(&e).unwrap());
        e.index.conn.execute_batch("DROP TABLE memory_chunks").unwrap();
        assert!(!lacks_vectors(&e).unwrap());
    }

    /// After such a round the page doesn't look at everything again.
    #[test]
    fn a_round_looked_at_every_session() {
        for (result, looked) in [
            (json!({}), true),
            (json!({"backup": {}, "errors": [{"step": "sync", "error": "gone"}]}), true),
            (json!({"errors": [{"step": "scan", "error": "busy"}]}), false),
            (json!({"errors": [{"step": "sync", "error": "gone"}, {"step": "backup", "error": "full"}]}), false),
            (json!({"paused": true}), false),
            (Value::Null, false),
        ] {
            assert_eq!(looked_at_all(&result), looked, "{result}");
        }
    }

    fn test_app(port: u16) -> (tempfile::TempDir, Shared) {
        let tmp = tempfile::tempdir().unwrap();
        let paths = Paths { config_file: tmp.path().join("config.toml"), data_dir: tmp.path().join("data") };
        let mut cfg = Config::load_or_init(&paths).unwrap();
        let base = tmp.path();
        cfg.agents.claude_dir = Some(base.join("claude/projects"));
        cfg.agents.codex_dir = Some(base.join("codex"));
        cfg.agents.agy_cli_dir = Some(base.join("agy-cli"));
        cfg.agents.agy_ide_dir = Some(base.join("agy-ide"));
        cfg.compression_level = 3;
        cfg.save(&paths).unwrap();
        let mut engine = Engine::open_at(paths).unwrap();
        engine.confirm_recovery_key().unwrap();
        let app = Arc::new(App {
            reader: Mutex::new(engine),
            slow_reader: Default::default(),
            job: Default::default(),
            scan: Default::default(),
            backfill_running: AtomicBool::new(false),
            index_damaged: AtomicBool::new(false),
            token: "test-token-123456789012345678901234".into(),
            port,
        });
        // Prevent background kick_scan from racing with unit-test mutations.
        app.scan.lock().unwrap().last = now_ms();
        (tmp, app)
    }

    fn http_call(port: u16, token: &str, method: &str, uri: &str, body: Option<Value>) -> (u16, String, Value) {
        let payload = body.map(|v| serde_json::to_string(&v).unwrap()).unwrap_or_default();
        let headers = if payload.is_empty() {
            String::new()
        } else {
            format!("Content-Type: application/json\r\nContent-Length: {}\r\n", payload.len())
        };
        let req = format!(
            "{method} {uri} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\nx-hibernut-token: {token}\r\n{headers}\r\n{payload}"
        );
        let mut raw = String::new();
        for attempt in 0..4 {
            raw.clear();
            let res = (|| -> std::io::Result<()> {
                let mut s = std::net::TcpStream::connect(("127.0.0.1", port))?;
                s.write_all(req.as_bytes())?;
                s.flush()?;
                s.read_to_string(&mut raw)?;
                Ok(())
            })();
            match res {
                Ok(()) => break,
                Err(e) if attempt < 3 => {
                    let _ = e;
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                Err(e) => panic!("http_call {method} {uri} failed: {e}"),
            }
        }
        let (head, body_str) = raw.split_once("\r\n\r\n").unwrap_or((&raw, ""));
        let code: u16 = head
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|c| c.parse().ok())
            .unwrap_or(0);
        let val = serde_json::from_str(body_str).unwrap_or_else(|_| Value::String(body_str.to_string()));
        (code, head.to_string(), val)
    }

    async fn call_api(port: u16, app: &Shared, method: &str, uri: &str, body: Option<Value>) -> (u16, String, Value) {
        let token = app.token.clone();
        let method = method.to_string();
        let uri = uri.to_string();
        tokio::task::spawn_blocking(move || http_call(port, &token, &method, &uri, body)).await.unwrap()
    }

    async fn wait_job(app: &Shared) -> Job {
        for _ in 0..3000 {
            let j = app.job.lock().unwrap().clone();
            if !j.running {
                return j;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        panic!("job timed out");
    }

    /// Building the routes panics when two of them overlap.
    #[test]
    fn routes_fit_together() {
        let (_tmp, app) = test_app(0);
        let _ = router(app);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn butler_overview_settings_policy_wake_and_recall() {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (tmp, app) = test_app(port);
        let app_srv = app.clone();
        let srv = tokio::spawn(async move {
            let _ = axum::serve(listener, router(app_srv)).await;
        });

        let proj = tmp.path().join("work/butler-demo");
        std::fs::create_dir_all(&proj).unwrap();

        // 1. CSP includes blob: for Share Card canvas PNG preview/copy/download.
        let (st, headers, _) = call_api(port, &app, "GET", "/", None).await;
        assert_eq!(st, 200);
        assert!(
            headers.to_ascii_lowercase().contains("content-security-policy: default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:"),
            "unexpected headers:\n{headers}"
        );

        // 2. Seed one old Claude session (45d) and one fresh Codex session (1d).
        let claude_id = "2c81d0e4-1111-4222-8333-944455556666";
        let codex_id = "019a0000-aaaa-7bbb-8ccc-dddddddddddd";
        let cwd = proj.to_string_lossy().to_string();
        let claude_dir = tmp.path().join("claude/projects").join(crate::agents::claude::project_dir_name(&cwd));
        std::fs::create_dir_all(&claude_dir).unwrap();
        let claude_file = claude_dir.join(format!("{claude_id}.jsonl"));
        let mut lines = vec![
            json!({"type":"user","cwd":cwd,"sessionId":claude_id,"timestamp":"2026-11-01T10:00:00Z","message":{"role":"user","content":"Why did we choose zstd butler_unique_marker_99?"}}),
            json!({"type":"assistant","cwd":cwd,"sessionId":claude_id,"timestamp":"2026-11-01T10:00:05Z","requestId":"req_butler_1","message":{"id":"msg_butler_1","model":"claude-sonnet-4-5","usage":{"input_tokens":1200,"output_tokens":400,"cache_read_input_tokens":300,"cache_creation_input_tokens":0},"content":[{"type":"text","text":format!("We chose zstd butler_unique_marker_99 for fast local compression. {}", "padding ".repeat(600))}]}}),
        ];
        for i in 0..30 {
            lines.push(json!({"type":"assistant","cwd":cwd,"sessionId":claude_id,"message":{"model":"claude-sonnet-4-5","content":[{"type":"text","text":format!("turn {i} {}", "compressible ".repeat(80))}]}}));
        }
        std::fs::write(&claude_file, lines.iter().map(|l| format!("{l}\n")).collect::<String>()).unwrap();
        let old_time = std::time::SystemTime::now() - std::time::Duration::from_secs(45 * 86_400);
        std::fs::File::options().write(true).open(&claude_file).unwrap().set_modified(old_time).unwrap();

        let codex_file = tmp.path().join(format!("codex/sessions/2026/12/29/rollout-2026-12-29T09-00-00-{codex_id}.jsonl"));
        std::fs::create_dir_all(codex_file.parent().unwrap()).unwrap();
        let rollout = [
            json!({"timestamp":"2026-12-29T09:00:00Z","type":"session_meta","payload":{"id":codex_id,"cwd":cwd,"model_provider":"openai"}}),
            json!({"type":"turn_context","payload":{"model":"gpt-5.5-codex","cwd":cwd}}),
            json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"Check butler_unique_marker_99 in active session"}]}}),
            json!({"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Verified butler_unique_marker_99 is active on hand."}]}}),
        ]
        .iter()
        .map(|l| format!("{l}\n"))
        .collect::<String>();
        std::fs::write(&codex_file, rollout).unwrap();

        {
            let mut e = app.reader.lock().unwrap();
            e.scan(&crate::engine::no_progress).unwrap();
            e.scan_usage(&crate::engine::no_progress).unwrap();
            e.semantic_backfill(Some(10), &crate::engine::no_progress).unwrap();
            assert_eq!(e.effective_put_away_mode(), ArchiveMode::Keep);
        }

        // 3. Fresh overview checks: 30-day default policy, onboarding_needed == true, month_usage present.
        let (st, _, ov) = call_api(port, &app, "GET", "/api/overview?scan=0", None).await;
        assert_eq!(st, 200);
        assert_eq!(ov["onboarding_done"], false);
        assert_eq!(ov["onboarding_needed"], true);
        assert_eq!(ov["auto_put_away_enabled"], true);
        assert_eq!(ov["auto_put_away_days"], 30);
        assert_eq!(ov["put_away_mode"], "auto");
        assert_eq!(ov["effective_put_away_mode"], "keep");
        assert_eq!(ov["put_away_ready_sessions"], 1);
        assert_eq!(ov["put_away_sessions"], 0);
        assert!(ov["month_usage"]["ready"].as_bool().unwrap());
        assert!(ov["semantic"]["indexed_chunks"].as_u64().unwrap() > 0);

        // 4. Settings: JSON bool/number/null/string values work cleanly; missing `value` is rejected.
        let (st_bad, _, _) = call_api(port, &app, "POST", "/api/settings", Some(json!({"key": "onboarding_done"}))).await;
        assert_ne!(st_bad, 200);

        let (st, _, _) = call_api(port, &app, "POST", "/api/settings", Some(json!({"key": "onboarding_done", "value": true}))).await;
        assert_eq!(st, 200);
        let (_, _, ov2) = call_api(port, &app, "GET", "/api/overview?scan=0", None).await;
        assert_eq!(ov2["onboarding_done"], true);
        assert_eq!(ov2["onboarding_needed"], false);

        let (st, _, _) = call_api(port, &app, "POST", "/api/settings", Some(json!({"key": "auto_archive_days", "value": 0}))).await;
        assert_eq!(st, 200);
        let (_, _, settings_off) = call_api(port, &app, "GET", "/api/settings", None).await;
        assert!(settings_off["auto_archive_days"].is_null());
        let (st, _, _) = call_api(port, &app, "POST", "/api/settings", Some(json!({"key": "auto_archive_days", "value": null}))).await;
        assert_eq!(st, 200);
        let (st, _, _) = call_api(port, &app, "POST", "/api/settings", Some(json!({"key": "auto_archive_days", "value": 30}))).await;
        assert_eq!(st, 200);
        let (st, _, _) = call_api(port, &app, "POST", "/api/settings", Some(json!({"key": "put_away_mode", "value": "auto"}))).await;
        assert_eq!(st, 200);
        {
            let mut e = app.reader.lock().unwrap();
            e.reload().unwrap();
            assert_eq!(e.cfg.put_away_mode, PutAwayMode::Auto);
            // Safe fallback to Keep when no destination is configured!
            assert_eq!(e.effective_put_away_mode(), ArchiveMode::Keep);
        }
        let (st, _, _) = call_api(port, &app, "POST", "/api/settings", Some(json!({"key": "put_away_mode", "value": "local"}))).await;
        assert_eq!(st, 200);
        {
            let mut e = app.reader.lock().unwrap();
            e.reload().unwrap();
            assert_eq!(e.cfg.put_away_mode, PutAwayMode::Local);
            assert_eq!(e.effective_put_away_mode(), ArchiveMode::Keep);
        }
        let _ = call_api(port, &app, "POST", "/api/settings", Some(json!({"key": "put_away_mode", "value": "auto"}))).await;

        // Explicit empty `keys: []` is a safe no-op (never falls through to archiving all old sessions).
        let (st, _, prev_empty) = call_api(port, &app, "POST", "/api/archive/preview", Some(json!({"keys": []}))).await;
        assert_eq!(st, 200);
        assert_eq!(prev_empty["sessions"], 0);

        // 5. Policy-driven put-away (`POST /api/archive` `{}` with omitted mode -> local Keep).
        let (st, _, _) = call_api(port, &app, "POST", "/api/archive", Some(json!({}))).await;
        assert_eq!(st, 200);
        let j = wait_job(&app).await;
        assert!(j.error.is_empty(), "archive error: {}", j.error);
        assert!(!claude_file.exists(), "put-away session file removed");

        let (_, _, ov3) = call_api(port, &app, "GET", "/api/overview?scan=0", None).await;
        assert_eq!(ov3["put_away_sessions"], 1);
        assert!(ov3["freed_bytes"].as_u64().unwrap() > 0, "freed_bytes should be > 0: {ov3}");

        // 6. Unified recall returns mixed Local + Archived hits with key, state, is_put_away, resume.
        let (st, _, rec) = call_api(port, &app, "GET", "/api/recall?query=butler_unique_marker_99", None).await;
        assert_eq!(st, 200);
        let hits = rec["hits"].as_array().unwrap();
        assert!(hits.len() >= 2, "expected hits across both sessions, got {}", hits.len());
        let claude_hit = hits.iter().find(|h| h["key"] == format!("claude:{claude_id}")).expect("claude hit");
        let codex_hit = hits.iter().find(|h| h["key"] == format!("codex:{codex_id}")).expect("codex hit");
        assert_eq!(claude_hit["state"], "archived");
        assert_eq!(claude_hit["is_put_away"], true);
        assert!(claude_hit["resume"].as_str().unwrap().contains(&format!("claude --resume {claude_id}")));
        assert_eq!(codex_hit["state"], "local");
        assert_eq!(codex_hit["is_put_away"], false);
        assert!(codex_hit["resume"].as_str().unwrap().contains(&format!("codex resume {codex_id}")));

        // 7. 1-step Wake: idempotent on already-local session; PathGone propagation & recovery on put-away Claude session.
        let (st, _, _) = call_api(port, &app, "POST", "/api/wake", Some(json!({"key": format!("codex:{codex_id}")}))).await;
        assert_eq!(st, 200);
        let j_local = wait_job(&app).await;
        assert!(j_local.error.is_empty());
        assert_eq!(j_local.result["woken"], false);
        assert_eq!(j_local.result["already_local"], true);
        assert!(j_local.result["resume"].as_str().unwrap().contains(&format!("codex resume {codex_id}")));

        // Rename project dir to verify PathGone propagates cleanly, then wake with new project_dir!
        let moved_proj = tmp.path().join("work/butler-demo-moved");
        std::fs::rename(&proj, &moved_proj).unwrap();
        // The temporary folder is behind a link on macOS.
        #[cfg(unix)]
        let moved_proj = moved_proj.canonicalize().unwrap();
        let (st, _, _) = call_api(port, &app, "POST", "/api/wake", Some(json!({"key": format!("claude:{claude_id}")}))).await;
        assert_eq!(st, 200);
        let j_gone = wait_job(&app).await;
        assert!(j_gone.error.contains("path_gone"), "expected path_gone error, got: {}", j_gone.error);

        let (st, _, _) = call_api(
            port,
            &app,
            "POST",
            "/api/wake",
            Some(json!({"key": format!("claude:{claude_id}"), "project_dir": moved_proj.to_string_lossy()})),
        )
        .await;
        assert_eq!(st, 200);
        let j_woken = wait_job(&app).await;
        assert!(j_woken.error.is_empty(), "wake error: {}", j_woken.error);
        assert_eq!(j_woken.result["woken"], true);
        assert_eq!(j_woken.result["already_local"], false);
        assert!(j_woken.result["resume"].as_str().unwrap().contains(&format!("claude --resume {claude_id}")));
        let restored_file = tmp
            .path()
            .join("claude/projects")
            .join(crate::agents::claude::project_dir_name(&moved_proj.to_string_lossy()))
            .join(format!("{claude_id}.jsonl"));
        assert!(restored_file.exists());

        // 8. `run_scheduled` respects wake grace period (does NOT immediately re-archive the just-woken old session).
        {
            let mut e = app.reader.lock().unwrap();
            let sched = e.run_scheduled(false, &crate::engine::no_progress).unwrap();
            assert!(sched.get("archive").is_none(), "recently woken session must not be re-archived during grace window");
            assert!(restored_file.exists());
        }

        srv.abort();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn semantic_enable_embeds_beyond_64_sessions_and_exposes_embedded_sessions() {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (tmp, app) = test_app(port);
        let app_srv = app.clone();
        let srv = tokio::spawn(async move {
            let _ = axum::serve(listener, router(app_srv)).await;
        });
        tokio::task::yield_now().await;

        // Seed 70 Claude sessions (>64 old batch cap) and BM25-index them first.
        let claude_dir = tmp.path().join("claude/projects/-w-bulk");
        std::fs::create_dir_all(&claude_dir).unwrap();
        for i in 0..70 {
            let sid = format!("70000000-1111-4222-8333-{i:012}");
            let line_u = json!({"type":"user","cwd":"/w/bulk","sessionId":sid,"timestamp":"2026-12-10T10:00:00Z","message":{"role":"user","content":format!("Bulk session {i} question")}});
            let line_a = json!({"type":"assistant","cwd":"/w/bulk","sessionId":sid,"timestamp":"2026-12-10T10:00:02Z","message":{"model":"claude-sonnet-4-5","content":[{"type":"text","text":format!("Bulk session {i} answer")}]}});
            std::fs::write(claude_dir.join(format!("{sid}.jsonl")), format!("{line_u}\n{line_a}\n")).unwrap();
        }

        let empty_models = tmp.path().join("empty-models");
        std::fs::create_dir_all(&empty_models).unwrap();
        let tmp_base = tmp.path().to_path_buf();

        let (st_before, st_after, job_done) = tokio::task::spawn_blocking({
            let app = app.clone();
            move || {
                let scoped = crate::recall::ScopedTestEmbedder::new(&tmp_base, false, &empty_models);
                {
                    let mut e = app.reader.lock().unwrap();
                    e.scan(&crate::engine::no_progress).unwrap();
                    e.semantic_backfill(None, &crate::engine::no_progress).unwrap();
                }
                let (_, _, before) = http_call(port, &app.token, "GET", "/api/semantic/status", None);

                scoped.set_test_embedder(true, &empty_models);
                let (code, _, _) = http_call(port, &app.token, "POST", "/api/semantic/enable", Some(json!({})));
                assert_eq!(code, 200);
                let mut fin = Job::default();
                for _ in 0..4000 {
                    let j = app.job.lock().unwrap().clone();
                    if !j.running {
                        fin = j;
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(15));
                }
                // The vectors are made in the background.
                for _ in 0..4000 {
                    if !app.backfill_running.load(Ordering::SeqCst) {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(15));
                }
                let (_, _, after) = http_call(port, &app.token, "GET", "/api/semantic/status", None);
                (before, after, fin)
            }
        })
        .await
        .unwrap();

        assert_eq!(st_before["indexed_sessions"], 70);
        assert_eq!(st_before["embedded_sessions"], 0);
        assert_eq!(st_before["model_ready"], false);

        assert!(job_done.error.is_empty(), "semantic-enable failed: {}", job_done.error);
        assert_eq!(job_done.result["backfill"]["remaining_sessions"], 70, "they don't keep other jobs waiting");

        assert_eq!(st_after["model_ready"], true);
        assert_eq!(st_after["indexed_sessions"], 70);
        assert_eq!(st_after["embedded_sessions"], 70);
        assert_eq!(st_after["pending_sessions"], 0);
        assert!(st_after["embedded_chunks"].as_u64().unwrap() >= 70);

        srv.abort();
    }

    /// A job comes first: no vectors are made while one runs, and it can start
    /// while they are made.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn vectors_are_in_nobodys_way() {
        let (tmp, app) = test_app(0);
        let _embedder = crate::recall::ScopedTestEmbedder::new(tmp.path(), true, tmp.path().join("no-models"));
        let file = tmp.path().join("claude/projects/-w-app/5b0c2d11-1111-4222-8333-944455556666.jsonl");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, json!({"type":"user","cwd":"/w/app","message":{"role":"user","content":"Where does the lantern hang?"}}).to_string() + "\n").unwrap();
        app.reader.lock().unwrap().scan(&crate::engine::no_progress).unwrap();
        let embedded = || app.reader.lock().unwrap().semantic_status().unwrap().embedded_sessions;
        let idle = || async {
            for _ in 0..3000 {
                if !app.backfill_running.load(Ordering::SeqCst) {
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            panic!("still making vectors");
        };

        let (go, wait) = std::sync::mpsc::channel::<()>();
        assert!(start_job(&app, "verify", move |_, _| Ok(json!(wait.recv().is_ok()))).is_ok());
        kick_index(&app);
        idle().await;
        let c = app.reader.lock().unwrap().semantic_status().unwrap().coverage;
        assert_eq!((c.complete, c.embedded_sessions), (true, 0), "its text can be searched already");
        // They are made once it is over.
        go.send(()).unwrap();
        wait_job(&app).await;
        idle().await;
        assert_eq!(embedded(), 1);

        // As if vectors were being made right now.
        app.backfill_running.store(true, Ordering::SeqCst);
        assert!(start_job(&app, "verify", |_, _| Ok(json!(1))).is_ok());
        assert_eq!(wait_job(&app).await.error, "");
        app.backfill_running.store(false, Ordering::SeqCst);

        // Also after a job for the index, and not while that is paused.
        app.reader.lock().unwrap().index.conn.execute_batch("DELETE FROM memory_vectors; UPDATE memory_sources SET model_id=''; INSERT OR REPLACE INTO kv(k, v) VALUES('memory_paused', '1')").unwrap();
        kick_index(&app);
        idle().await;
        assert_eq!(embedded(), 0);
        assert!(start_semantic_backfill(AxState(app.clone())).await.is_ok());
        assert_eq!(wait_job(&app).await.error, "");
        idle().await;
        assert_eq!(embedded(), 1);
    }

    /// Otherwise everything would be "busy" until hibernut is started again.
    #[tokio::test]
    async fn a_job_that_panics_is_over() {
        let (_tmp, app) = test_app(0);
        assert!(start_job(&app, "backup", |_, _| panic!("boom")).is_ok());
        let j = wait_job(&app).await;
        assert!(!j.error.is_empty() && j.finished > 0, "{}", j.error);
        assert!(start_job(&app, "backup", |_, _| Ok(json!(1))).is_ok());
        let j = wait_job(&app).await;
        assert!(j.error.is_empty() && j.result == json!(1), "{}", j.error);
    }

    /// "Denied" would be a lie while it is being carried out.
    #[tokio::test]
    async fn a_request_being_carried_out_cant_be_denied() {
        let (_tmp, app) = test_app(0);
        app.reader.lock().unwrap().index.add_request("r-12345678", "archive", "{}", "x").unwrap();
        let deny = || decide_request(AxState(app.clone()), AxPath(("r-12345678".into(), "deny".into())));
        let (go, wait) = std::sync::mpsc::channel::<()>();
        assert!(start_job(&app, "request", move |_, _| Ok(json!(wait.recv().is_ok()))).is_ok());
        assert_eq!(deny().await.err().map(|e| e.0), Some(StatusCode::CONFLICT));
        go.send(()).unwrap();
        wait_job(&app).await;
        assert!(deny().await.is_ok());
        assert_eq!(app.reader.lock().unwrap().index.request("r-12345678").unwrap().unwrap().status, "denied");
    }

    /// The rest of the page works on while a backup location doesn't answer, or
    /// another program is slow.
    #[cfg(feature = "remote")]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn slow_things_hold_nobody_up() {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (_tmp, app) = test_app(port);
        let app_srv = app.clone();
        let srv = tokio::spawn(async move {
            let _ = axum::serve(listener, router(app_srv)).await;
        });
        std::env::set_var("NO_PROXY", "127.0.0.1");
        // Takes connections, and never says anything.
        let silent = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let endpoint = format!("http://{}", silent.local_addr().unwrap());
        let app2 = app.clone();
        let adding = tokio::spawn(async move {
            call_api(port, &app2, "POST", "/api/destinations", Some(json!({"type": "webdav", "endpoint": endpoint, "username": "u", "password": "p", "passphrase": "correct horse battery"}))).await.0
        });
        let wait = std::time::Duration::from_secs(30);
        let conn = tokio::time::timeout(wait, silent.accept()).await.expect("nobody came").unwrap();
        let answer = tokio::time::timeout(wait, call_api(port, &app, "GET", "/api/requests", None)).await;
        assert_eq!(answer.expect("this waited for the backup location").0, 200);
        assert!(!adding.is_finished());
        drop((silent, conn));
        assert_eq!(adding.await.unwrap(), 400);

        let held = app.clone();
        let (code, _, v) = tokio::task::spawn_blocking(move || {
            let _reader = held.reader.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            http_call(port, &held.token, "POST", "/api/mcp/install", Some(json!({"targets": ["agy"]})))
        })
        .await
        .unwrap();
        assert_eq!((code, v["results"].as_array().map(Vec::len)), (200, Some(1)), "{v}");
        srv.abort();
    }

    #[cfg(feature = "remote")]
    #[test]
    fn pkce_helpers() {
        assert_eq!(hex::encode(sha256(b"abc")), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(base64_url_nopad(&[0xfb, 0xff]), "-_8");
    }
    #[test]
    fn url_codec() {
        assert_eq!(urldec("4%2F0Ab+c"), "4/0Ab c");
        assert_eq!(urlenc("a b/c"), "a%20b%2Fc");
    }
}
