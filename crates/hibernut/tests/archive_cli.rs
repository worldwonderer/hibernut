//! Archiving and restoring as a user or a script sees it: the real binary with
//! its own folders, its JSON and its exit codes. Nothing here touches the
//! session folders of the computer it runs on.

use hibernut::archive::{ArchiveSelect, DISK_FULL};
use hibernut::backend::{Backend, LocalBackend};
use hibernut::config::{Config, Paths};
use hibernut::engine::{no_progress, ArchiveMode, Engine, RestoreOpts};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, SystemTime};

/// One computer: hibernut's own folder and those of the tools.
struct Pc {
    base: PathBuf,
}

impl Pc {
    fn new(base: &Path, name: &str) -> Pc {
        let pc = Pc { base: base.join(name) };
        for d in ["claude", "codex", "agy-cli", "agy-ide", "models", "home"] {
            std::fs::create_dir_all(pc.base.join(d)).unwrap();
        }
        // The same folders in the settings, for the tests that use the library.
        let mut cfg = Config::load_or_init(&pc.paths()).unwrap();
        cfg.device_name = name.into();
        cfg.agents.claude_dir = Some(pc.dir("claude"));
        cfg.agents.codex_dir = Some(pc.dir("codex"));
        cfg.agents.agy_cli_dir = Some(pc.dir("agy-cli"));
        cfg.agents.agy_ide_dir = Some(pc.dir("agy-ide"));
        cfg.check_updates = false;
        cfg.save(&pc.paths()).unwrap();
        pc.engine();
        pc
    }

    fn dir(&self, name: &str) -> PathBuf {
        self.base.join(name)
    }

    fn paths(&self) -> Paths {
        Paths { config_file: self.base.join("home/config.toml"), data_dir: self.base.join("home/data") }
    }

    /// Its recovery key is saved, so archiving may remove originals.
    fn engine(&self) -> Engine {
        let mut e = Engine::open_at(self.paths()).unwrap();
        e.confirm_recovery_key().unwrap();
        e
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_hibernut"));
        c.args(args)
            .env("HIBERNUT_HOME", self.dir("home"))
            .env("HIBERNUT_CLAUDE_DIR", self.dir("claude"))
            .env("HIBERNUT_CODEX_DIR", self.dir("codex"))
            .env("HIBERNUT_AGY_CLI_DIR", self.dir("agy-cli"))
            .env("HIBERNUT_AGY_IDE_DIR", self.dir("agy-ide"))
            .env("HIBERNUT_MODEL_DIR", self.dir("models"))
            .env("HIBERNUT_SEMANTIC_TEST_EMBEDDER", "1")
            .env("HIBERNUT_LANG", "en")
            .env("HIBERNUT_PASSPHRASE", "test passphrase")
            .stdin(Stdio::null());
        c
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    fn ok(&self, args: &[&str]) -> String {
        let out = self.run(args);
        assert!(out.status.success(), "{args:?}\n{}\n{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap()
    }

    /// Runs with `--json`: whether it succeeded, and the one value on stdout.
    fn json(&self, args: &[&str]) -> (bool, Value) {
        let out = self.run(&[args, &["--json"]].concat());
        let v = serde_json::from_slice(&out.stdout);
        let v = v.unwrap_or_else(|e| panic!("{args:?}: {e}\n{}\n{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)));
        (out.status.success(), v)
    }

    fn claude(&self, id: &str, project: &Path, text: &str, days: u64) -> PathBuf {
        let cwd = project.to_string_lossy();
        let lines = [
            json!({"type":"user","cwd":cwd,"sessionId":id,"timestamp":"2026-11-01T10:00:00Z","message":{"role":"user","content":text}}),
            json!({"type":"assistant","cwd":cwd,"sessionId":id,"timestamp":"2026-11-01T10:00:05Z","message":{"model":"claude-sonnet-4-6","content":[{"type":"text","text":"compressible ".repeat(400)}]}}),
        ];
        let p = self.dir("claude").join(hibernut::agents::claude::project_dir_name(&cwd)).join(format!("{id}.jsonl"));
        put(&p, &lines.map(|l| format!("{l}\n")).concat(), days)
    }

    fn codex(&self, id: &str, project: &Path, text: &str, days: u64) -> PathBuf {
        let lines = [
            json!({"timestamp":"2026-11-02T09:00:00Z","type":"session_meta","payload":{"id":id,"cwd":project,"model_provider":"openai"}}),
            json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":text}]}}),
            json!({"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"done ".repeat(900)}]}}),
        ];
        let p = self.dir("codex").join(format!("sessions/2026/11/02/rollout-2026-11-02T09-00-00-{id}.jsonl"));
        put(&p, &lines.map(|l| format!("{l}\n")).concat(), days)
    }
}

fn put(p: &Path, text: &str, days: u64) -> PathBuf {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
    let t = SystemTime::now() - Duration::from_secs(days * 86_400 + 60);
    std::fs::File::options().write(true).open(p).unwrap().set_modified(t).unwrap();
    p.to_path_buf()
}

/// Makes a folder and names it the way a shell in it would.
fn folder(base: &Path, rel: &str) -> PathBuf {
    let p: PathBuf = base.join(rel).components().collect();
    std::fs::create_dir_all(&p).unwrap();
    if cfg!(windows) { p } else { p.canonicalize().unwrap() }
}

fn keys(items: &Value) -> Vec<String> {
    let mut out: Vec<String> = items.as_array().unwrap().iter().map(|i| i["key"].as_str().or(i.as_str()).unwrap().to_string()).collect();
    out.sort();
    out
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

const A: &str = "aaaaaaaa-1111-4222-8333-000000000001";
const B: &str = "bbbbbbbb-1111-4222-8333-000000000002";
const C: &str = "cccccccc-1111-4222-8333-000000000003";
const X: &str = "019a0000-1111-7222-8333-000000000004";

/// Three old sessions and one of last week; the old ones' keys, sorted.
fn four(pc: &Pc) -> (PathBuf, Vec<String>) {
    let proj = pc.base.join("work/app");
    std::fs::create_dir_all(&proj).unwrap();
    pc.claude(A, &proj, "alpha question", 40);
    pc.claude(B, &proj, "beta question", 50);
    pc.claude(C, &proj, "gamma question", 7);
    pc.codex(X, &proj, "delta question", 60);
    (proj, vec![format!("claude:{A}"), format!("claude:{B}"), format!("codex:{X}")])
}

struct Server {
    child: Child,
    port: u16,
    token: String,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Server {
    fn start(pc: &Pc, args: &[&str]) -> Server {
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let mut cfg = Config::load_or_init(&pc.paths()).unwrap();
        cfg.web.port = port;
        cfg.save(&pc.paths()).unwrap();
        let token = hibernut::web::load_token(&pc.paths()).unwrap();
        let child = pc.command(args).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        let s = Server { child, port, token };
        for _ in 0..200 {
            if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
                return s;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("the server didn't start");
    }

    fn try_call(&self, method: &str, path: &str, body: &str) -> std::io::Result<String> {
        let mut s = std::net::TcpStream::connect(("127.0.0.1", self.port))?;
        let head = format!("Host: 127.0.0.1:{}\r\nConnection: close\r\nx-hibernut-token: {}\r\nContent-Type: application/json\r\nContent-Length: {}", self.port, self.token, body.len());
        s.write_all(format!("{method} {path} HTTP/1.1\r\n{head}\r\n\r\n{body}").as_bytes())?;
        let mut out = String::new();
        s.read_to_string(&mut out)?;
        Ok(out)
    }

    fn call(&self, method: &str, path: &str, body: Value) -> Value {
        let body = if body.is_null() { String::new() } else { body.to_string() };
        let raw = self.try_call(method, path, &body).unwrap();
        let (head, body) = raw.split_once("\r\n\r\n").unwrap();
        assert!(head.starts_with("HTTP/1.1 200"), "{method} {path}: {raw}");
        serde_json::from_str(body).unwrap()
    }

    fn get(&self, path: &str) -> Value {
        self.call("GET", path, Value::Null)
    }

    /// Start a job, wait for it, and hand back all of it.
    fn job(&self, path: &str, body: Value) -> Value {
        self.call("POST", path, body);
        for _ in 0..600 {
            let j = self.get("/api/job");
            if j["running"] == false {
                return j;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("{path} took too long");
    }
}

/// Issue #6: every way to archive picks the same sessions.
#[test]
fn every_way_to_archive_picks_the_same_sessions() {
    let tmp = tempfile::tempdir().unwrap();
    let pc = Pc::new(tmp.path(), "a");
    let (proj, old) = four(&pc);
    // Choosing "automatic after 90 days" and "old after 30" apart from each
    // other: manual ways go by the second only.
    let mut cfg = Config::load_or_init(&pc.paths()).unwrap();
    (cfg.auto_archive_days, cfg.old_after_days, cfg.onboarding_done) = (Some(90), 30, true);
    cfg.save(&pc.paths()).unwrap();

    let listed = |args: &[&str]| keys(&pc.json(&[&["sessions", "--can-archive"], args].concat()).1["items"]);
    let planned = |args: &[&str]| {
        let (ok, v) = pc.json(&[&["archive", "--dry-run"], args].concat());
        assert!(ok && v["dry_run"] == true && v["error"].is_null(), "{v}");
        assert_eq!(keys(&v["items"]), keys(&v["archived"]));
        keys(&v["archived"])
    };
    assert_eq!(listed(&[]), old);
    for args in [&[][..], &["--agent", "claude"], &["--query", "beta"], &["--limit", "2"], &["--limit", "1", "--by-size"], &["--agent", "codex", "--query", "beta"], &["--account", "nobody"]] {
        assert_eq!(listed(args), planned(args), "{args:?}");
    }
    assert_eq!(planned(&["--agent", "codex"]), [format!("codex:{X}")]);
    assert_eq!(planned(&["--older-than", "5d"]).len(), 4);
    // The filter comes before the limit: the newest old session is Claude's.
    assert_eq!(planned(&["--agent", "codex", "--limit", "1"]), [format!("codex:{X}")]);

    // One that was just restored stays out of all of them, and they say so.
    assert!(pc.json(&["archive", A, "--yes"]).0);
    let (ok, back) = pc.json(&["restore", A]);
    let until = back["protected_until"].as_i64().unwrap();
    let now = hibernut::util::now_ms();
    assert!(ok && until > now + 28 * 60_000 && until <= now + 30 * 60_000, "{back}");
    let left = &old[1..];
    assert_eq!(listed(&[]), left);
    assert_eq!(planned(&[]), left);
    let (_, v) = pc.json(&["archive", "--dry-run"]);
    let g = &v["skipped_grace"][0];
    assert_eq!((text(&g["key"]), text(&g["code"]), g["protected_until"].as_i64()), (old[0].as_str(), "grace", Some(until)));

    let web = Server::start(&pc, &["web", "--no-open"]);
    let p = web.call("POST", "/api/archive/preview", json!({}));
    assert_eq!(keys(&p["items"]), left, "{p}");
    assert_eq!((keys(&p["skipped_grace"]), p["older_than_days"].as_i64()), (vec![old[0].clone()], Some(30)));
    let it = &p["items"].as_array().unwrap().iter().find(|i| i["key"] == *old[1]).unwrap();
    assert_eq!((text(&it["short_id"]), text(&it["title"]), text(&it["agent"]), text(&it["state"])), (&B[..8], "beta question", "claude", "local"));
    assert!(text(&it["project"]) == proj.to_string_lossy() && it["size"].as_u64() > Some(1000) && it["mtime"].as_i64() > Some(0) && !text(&it["destination"]).is_empty());
    let o = web.get("/api/overview?scan=0");
    assert_eq!((o["archivable"].as_u64(), o["put_away_ready_sessions"].as_u64()), (Some(2), Some(2)), "protected ones don't count");
    let page = web.get("/api/sessions?can_archive=1");
    assert_eq!((keys(&page["items"]), page["total"].as_u64()), (left.to_vec(), Some(2)));
    let rows = web.get("/api/sessions");
    let of = |k: &str| rows["items"].as_array().unwrap().iter().find(|r| r["key"] == *k).unwrap()["protected_until"].clone();
    assert!(of(&old[0]).as_i64() == Some(until) && of(&old[1]).is_null());
    assert_eq!(web.get(&format!("/api/session/{}", old[0]))["protected_until"].as_i64(), Some(until));

    // Ticked before one was restored and another was used again: the batch
    // leaves those alone and says why. Naming one still works.
    pc.claude(B, &proj, "beta question, continued", 0);
    let j = web.job("/api/archive", json!({"keys": old, "batch": true}));
    let r = &j["result"];
    assert_eq!(keys(&r["archived"]), [old[2].clone()], "{j}");
    assert_eq!((keys(&r["skipped_grace"]), keys(&r["skipped_in_use"])), (vec![old[0].clone()], vec![old[1].clone()]));
    assert_eq!((j["steps"].clone(), text(&j["stage"]), text(&j["error"])), (json!(["scan", "backup", "verify", "archive"]), "archive", ""));
    let j = web.job("/api/archive", json!({"keys": [old[0]]}));
    assert_eq!(keys(&j["result"]["archived"]), [old[0].clone()], "{j}");
    let j = web.job("/api/archive", json!({"keys": [old[0]], "batch": true}));
    assert_eq!(text(&j["result"]["skipped"][0]["code"]), "already_archived", "{j}");
}

/// Claude Code would go on in a new file without the earlier messages.
#[test]
fn a_session_still_open_in_claude_stays() {
    let tmp = tempfile::tempdir().unwrap();
    let pc = Pc::new(tmp.path(), "a");
    let (_, old) = four(&pc);
    // Next to the folder of the sessions, as in ~/.claude.
    let record = pc.dir("sessions").join("1.json");
    let now = hibernut::util::now_ms();
    put(&record, &json!({"pid": std::process::id(), "sessionId": A, "startedAt": now, "status": "idle"}).to_string(), 0);

    let left = &old[1..];
    assert_eq!(keys(&pc.json(&["sessions", "--can-archive"]).1["items"]), left);
    let (ok, v) = pc.json(&["archive", "--dry-run"]);
    assert!(ok && keys(&v["archived"]) == left, "{v}");
    let it = &v["skipped_in_use"][0];
    assert!(text(&it["key"]) == old[0] && text(&it["reason"]).contains("open in its tool"), "{v}");
    let e = pc.engine();
    let o = e.overview().unwrap();
    assert_eq!((o.archivable, o.archivable_held), (2, 1));
    drop(e);

    // Not by name either, and not through the page or the library.
    let (_, v) = pc.json(&["archive", A, "--yes"]);
    assert_eq!((keys(&v["archived"]), keys(&v["skipped_in_use"])), (vec![], vec![old[0].clone()]), "{v}");
    let web = Server::start(&pc, &["web", "--no-open"]);
    let j = web.job("/api/archive", json!({"keys": [old[0]]}));
    assert_eq!((keys(&j["result"]["archived"]), keys(&j["result"]["skipped_in_use"])), (vec![], vec![old[0].clone()]), "{j}");
    drop(web);
    let mut e = pc.engine();
    let r = e.archive(&old[..1], ArchiveMode::Keep, false, &no_progress).unwrap();
    assert!(r.archived.is_empty() && r.skipped_in_use.len() == 1, "{r:?}");
    let r = e.delete(&old[..1], &no_progress).unwrap();
    assert!(r.deleted.is_empty() && r.skipped_in_use == old[..1], "{r:?}");

    // Opened after it was picked, while the archiving was running.
    std::fs::remove_file(&record).unwrap();
    let open = |stage: &str, _: usize, _: usize, _: &str| {
        if stage == "verify" {
            put(&record, &json!({"pid": std::process::id(), "sessionId": A, "startedAt": now}).to_string(), 0);
        }
    };
    let r = e.archive(&old[..1], ArchiveMode::Keep, false, &open).unwrap();
    assert!(r.archived.is_empty() && r.skipped_in_use.len() == 1, "{r:?}");

    std::fs::remove_file(&record).unwrap();
    let r = e.archive(&old[..1], ArchiveMode::Keep, false, &no_progress).unwrap();
    assert_eq!(r.archived.len(), 1, "{r:?}");
}

/// `--query` decides what is taken away, so it takes only sessions that have
/// every word, wherever in them.
#[test]
fn archive_by_words_takes_only_sessions_with_all_of_them() {
    let tmp = tempfile::tempdir().unwrap();
    let pc = Pc::new(tmp.path(), "a");
    let proj = pc.dir("work");
    pc.claude(A, &proj, "the backfill of all orders needs a checkpoint", 40);
    pc.claude(B, &proj, "orders and a checkpoint, nothing else", 50);
    pc.claude(C, &proj, "checkpoint backfill", 45);
    pc.codex(X, &proj, "orders: checkpoint backfill", 60);
    pc.engine();
    let planned = |q: &str| {
        let (ok, v) = pc.json(&["archive", "--dry-run", "--query", q]);
        assert!(ok, "{v}");
        keys(&v["archived"])
    };
    let (a, b, c, x) = (format!("claude:{A}"), format!("claude:{B}"), format!("claude:{C}"), format!("codex:{X}"));
    assert_eq!(planned("orders checkpoint"), [a.clone(), b.clone(), x.clone()]);
    assert_eq!(planned("\"checkpoint backfill\""), [c.clone(), x.clone()]);
    for nothing in ["orders backfill checkpoint missing", "\"\"", "\"orders backfill\""] {
        assert!(planned(nothing).is_empty(), "{nothing}");
    }
    let (ok, v) = pc.json(&["archive", "--yes", "--query", "orders backfill checkpoint"]);
    assert!(ok && keys(&v["archived"]) == [a, x], "{v}");
    assert_eq!(keys(&pc.json(&["sessions", "--can-archive"]).1["items"]), [b, c]);
}

/// Issue #6: a session that was named but doesn't fit a filter is a mistake,
/// not something to do half of.
#[test]
fn a_named_session_that_contradicts_a_filter_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let pc = Pc::new(tmp.path(), "a");
    let (_, old) = four(&pc);
    for (args, id, filter) in [
        (&["--agent", "codex"][..], "bbbbbbbb", "--agent codex"),
        (&["--query", "beta"], "aaaaaaaa", "--query beta"),
        (&["--account", "nobody"], "bbbbbbbb", "--account nobody"),
        (&["--older-than", "45d"], "aaaaaaaa", "--older-than 45d"),
    ] {
        for how in ["--yes", "--dry-run"] {
            let (ok, v) = pc.json(&[&["archive", "bbbbbbbb", "aaaaaaaa", how][..], args].concat());
            let said = text(&v["error"]);
            assert!(!ok && said.contains(id) && said.contains(filter) && v["code"] == "filter_conflict", "{v}");
        }
    }
    assert_eq!(keys(&pc.json(&["sessions", "--can-archive"]).1["items"]), old, "nothing happened");
    // Its age alone is no reason: it was named.
    let (ok, v) = pc.json(&["archive", "cccccccc", "--agent", "claude", "--yes"]);
    assert!(ok && keys(&v["archived"]) == [format!("claude:{C}")], "{v}");
    assert!(!pc.json(&["archive", "nosuchsession", "--yes"]).0);
}

#[test]
fn json_is_json_whatever_happens() {
    let tmp = tempfile::tempdir().unwrap();
    let pc = Pc::new(tmp.path(), "a");
    let (_, old) = four(&pc);
    let (ok, v) = pc.json(&["archive"]);
    assert!(!ok && text(&v["error"]).contains("--yes") && v["code"] == "other", "{v}");
    for args in [&["restore", "nope"][..], &["wake", "nope"], &["backup"], &["sessions", "--agent", "nope"], &["sessions", "--device", "nope"], &["archive", "--older-than", "nope"]] {
        let (ok, v) = pc.json(args);
        assert!(!ok && !text(&v["error"]).is_empty() && !text(&v["code"]).is_empty(), "{args:?} {v}");
    }

    let (ok, all) = pc.json(&["sessions"]);
    assert!(ok && all["total"] == 4 && keys(&all["items"]).len() == 4);
    let (_, one) = pc.json(&["sessions", "--limit", "1"]);
    assert!(one["total"] == 4 && keys(&one["items"]).len() == 1);
    let (ok, found) = pc.json(&["search", "beta"]);
    assert!(ok && found["total"] == 1 && keys(&found["items"]) == [old[1].clone()] && text(&found["items"][0]["snippet"]).contains("beta"), "{found}");
    let (ok, devices) = pc.json(&["devices"]);
    assert!(ok && devices["items"][0]["this"] == true && devices["items"][0]["name"] == "a", "{devices}");
    assert_eq!(pc.json(&["sync"]), (true, json!({"sync": [], "error": null})));
    // This computer by name; what is elsewhere can't be archived here.
    assert_eq!(keys(&pc.json(&["archive", "--dry-run", "--device", "a"]).1["archived"]), old);

    // On screen: a page, how many there are, and what the marks mean.
    let screen = pc.ok(&["sessions", "--limit", "1"]);
    assert!(screen.contains("Showing 1 of 4") && screen.contains("C Claude Code"), "{screen}");
    let screen = pc.ok(&["sessions", "--all"]);
    assert!(!screen.contains("Showing") && screen.contains("> Codex"), "{screen}");
}

/// Issue #6: `--json` changes what is printed, not what is done; and a backup
/// location that fails is a failure.
#[test]
fn backup_json_syncs_and_a_missing_destination_is_a_failure() {
    let tmp = tempfile::tempdir().unwrap();
    let pc = Pc::new(tmp.path(), "a");
    let (_, old) = four(&pc);
    let (nas, usb) = (tmp.path().join("nas"), tmp.path().join("usb"));
    pc.ok(&["dest", "add", "folder", nas.to_str().unwrap(), "--name", "nas"]);
    let synced = |name: &str| {
        let o = pc.json(&["status"]).1;
        o["destinations"].as_array().unwrap().iter().find(|d| d["name"] == name).unwrap()["last_sync"].as_i64().unwrap()
    };
    let first = synced("nas");
    std::thread::sleep(Duration::from_millis(20));
    let (ok, v) = pc.json(&["backup"]);
    assert!(ok && v["error"].is_null() && v["failed"] == json!([]), "{v}");
    assert!(v["snapshots"].is_u64() && v["new_bytes"].is_u64(), "still at the top: {v}");
    assert_eq!((text(&v["sync"][0]["destination"]), v["sync"][0]["error"].is_null()), ("nas", true));
    assert!(synced("nas") > first, "it synced");

    // The second one is unplugged after its first sync.
    pc.ok(&["dest", "add", "folder", usb.to_str().unwrap(), "--name", "usb"]);
    std::fs::rename(&usb, tmp.path().join("drawer")).unwrap();
    pc.claude(C, &pc.base.join("work/app"), "gamma question, continued", 3);
    for args in [&["backup"][..], &["sync"], &["archive", "--yes", "--agent", "codex"]] {
        let (ok, v) = pc.json(args);
        let of = |name: &str| v["sync"].as_array().unwrap().iter().find(|r| r["destination"] == name).cloned().unwrap();
        assert!(!ok && text(&v["error"]).contains("usb"), "{args:?} {v}");
        assert!(of("nas")["error"].is_null() && of("usb")["code"] == "destination_unreachable", "{args:?} {v}");
        if args[0] == "backup" {
            assert_eq!(v["snapshots"], 1, "the report is all there: {v}");
        }
        if args[0] == "archive" {
            let f = &v["failed"][0];
            assert!(v["archived"] == json!([]) && f["key"] == *old[2] && f["code"] == "destination_unreachable" && text(&f["reason"]).contains("usb"), "{v}");
        }
        assert!(!pc.run(args).status.success(), "without --json too");
    }
    assert!(!usb.exists(), "nothing was started over in the drive's place");
    // Kept here it doesn't need the drive, but the failed sync still shows.
    pc.ok(&["settings", "put-away-mode", "local"]);
    let (ok, v) = pc.json(&["archive", "--yes", "--agent", "codex"]);
    assert!(!ok && keys(&v["archived"]) == [old[2].clone()] && v["failed"] == json!([]) && text(&v["error"]).contains("usb"), "{v}");
    // What the page says about where the copy is.
    let copies = || {
        let e = pc.engine();
        let c = e.copies(&e.index.session(&old[2]).unwrap().unwrap()).unwrap();
        assert!(c.complete && c.here && c.last_seen.is_empty());
        (c.confirmed.join(" "), c.unconfirmed.join(" "))
    };
    assert_eq!(copies(), ("nas".into(), "usb".into()));
    std::fs::rename(tmp.path().join("drawer"), &usb).unwrap();
    assert!(pc.json(&["backup"]).0);
    assert_eq!(copies(), ("nas usb".into(), "".into()));
}

/// A folder where writing packs fails like on a full disk.
struct Full(LocalBackend);

impl Backend for Full {
    fn label(&self) -> String {
        self.0.label()
    }
    fn put(&self, key: &str, data: &[u8]) -> anyhow::Result<()> {
        if key.starts_with("packs/") {
            return Err(anyhow::Error::new(std::io::Error::from(std::io::ErrorKind::StorageFull)).context(format!("couldn't write {key}")));
        }
        self.0.put(key, data)
    }
    fn get(&self, key: &str) -> anyhow::Result<Vec<u8>> {
        self.0.get(key)
    }
    fn exists(&self, key: &str) -> anyhow::Result<bool> {
        self.0.exists(key)
    }
    fn list(&self, prefix: &str) -> anyhow::Result<Vec<String>> {
        self.0.list(prefix)
    }
    fn delete(&self, key: &str) -> anyhow::Result<()> {
        self.0.delete(key)
    }
}

#[test]
fn a_full_disk_is_in_the_report_and_removes_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let pc = Pc::new(tmp.path(), "a");
    let (_, old) = four(&pc);
    let mut e = pc.engine();
    e.scan(&no_progress).unwrap();
    let stages = std::sync::Mutex::new(vec![]);
    let note = |stage: &str, _: usize, _: usize, _: &str| {
        let mut s = stages.lock().unwrap();
        if s.last().is_none_or(|l| l != stage) {
            s.push(stage.to_string());
        }
    };
    assert_eq!(e.archive(&old[..1], ArchiveMode::Keep, false, &note).unwrap().archived, old[..1]);
    let mut seen = stages.into_inner().unwrap();
    seen.dedup();
    seen.retain(|s| ["backup", "verify", "archive"].contains(&s.as_str()));
    assert_eq!(seen, ["backup", "verify", "archive"], "the stages are the real ones");
    e.store.local = Box::new(Full(LocalBackend::new(pc.paths().store_dir(), "here")));
    let rep = e.archive(&old, ArchiveMode::Keep, false, &no_progress).unwrap();
    assert!(rep.archived.is_empty() && rep.skipped.len() == 1, "{rep:?}");
    let failed: Vec<_> = rep.failed.iter().map(|f| (f.key.clone(), f.code)).collect();
    assert_eq!(failed, [(old[1].clone(), DISK_FULL), (old[2].clone(), DISK_FULL)]);
    assert!(rep.failed.iter().all(|f| !f.title.is_empty() && !f.reason.is_empty()));

    // The same while moving out, with the backup location full.
    drop(e);
    let mut e = pc.engine();
    e.cfg.destinations.push(hibernut::config::Destination { name: "nas".into(), kind: hibernut::config::DestinationKind::Folder { path: tmp.path().join("nas") } });
    e.save_config().unwrap();
    let mut e = pc.engine();
    e.store.remotes[0] = Box::new(Full(LocalBackend::new(tmp.path().join("nas/hibernut-store"), "nas")));
    let rep = e.archive(&old[1..], ArchiveMode::Move, false, &no_progress).unwrap();
    assert!(rep.archived.is_empty() && rep.failed.len() == 2 && rep.failed.iter().all(|f| f.code == DISK_FULL), "{rep:?}");
    let (ok, left) = pc.json(&["sessions", "--can-archive"]);
    assert!(ok && keys(&left["items"]) == old[1..], "the originals are still here");
}

/// An AI's request that didn't archive anything is a failed one, and says why.
#[test]
fn an_approved_request_that_fails_says_so() {
    let tmp = tempfile::tempdir().unwrap();
    let pc = Pc::new(tmp.path(), "a");
    let (_, old) = four(&pc);
    let mut e = pc.engine();
    e.scan(&no_progress).unwrap();
    hibernut::mcp::call(&mut e, "archive_sessions", &json!({"ids": old})).unwrap();
    let asked = e.index.requests(true).unwrap().remove(0);
    for key in &old {
        let title = e.index.session(key).unwrap().unwrap().meta.title;
        assert!(asked.summary.contains(&title), "it names what it is about: {}", asked.summary);
    }
    let id = asked.id;
    e.store.local = Box::new(Full(LocalBackend::new(pc.paths().store_dir(), "here")));
    let err = format!("{:#}", hibernut::mcp::execute_request(&mut e, &id).unwrap_err());
    assert!(err.starts_with("Nothing was archived: ") || err.starts_with("没有归档任何会话："), "{err}");
    assert_eq!(e.index.request(&id).unwrap().unwrap().status, "failed");
}

/// Issue #6: `--map` takes whole folders and the new one must exist.
#[test]
fn restore_checks_where_the_project_goes() {
    let tmp = tempfile::tempdir().unwrap();
    let pc = Pc::new(tmp.path(), "a");
    let proj = tmp.path().join("work/app");
    let new = folder(tmp.path(), "moved/app");
    folder(tmp.path(), "work/ap");
    std::fs::create_dir_all(&proj).unwrap();
    pc.claude(A, &proj, "alpha question", 40);
    assert!(pc.json(&["archive", "--yes"]).0);
    std::fs::remove_dir(&proj).unwrap();

    let map = |from: &Path, to: &Path| format!("{}={}", from.display(), to.display());
    let (ok, v) = pc.json(&["restore", A]);
    assert!(!ok && v["code"] == "path_gone" && v["project"] == *proj.to_string_lossy() && text(&v["error"]).contains("--project-dir"), "{v}");
    // A form field left empty is no answer.
    let blank = pc.engine().restore(&format!("claude:{A}"), &RestoreOpts { project_dir: Some(" ".into()), ..Default::default() });
    assert!(blank.unwrap_err().is::<hibernut::engine::PathGone>());
    // "work/ap" is the start of the text, but not a folder above it.
    let (ok, v) = pc.json(&["restore", A, "--map", &map(&tmp.path().join("work/ap"), &new)]);
    assert!(!ok && text(&v["error"]).contains("isn't this session's project folder"), "{v}");
    let missing = tmp.path().join("missing");
    for args in [["--map".to_string(), map(&proj, &missing)], ["--project-dir".to_string(), missing.display().to_string()], ["--map".to_string(), "nonsense".to_string()]] {
        let (ok, v) = pc.json(&["restore", A, &args[0], &args[1]]);
        assert!(!ok && !text(&v["error"]).is_empty(), "{v}");
    }
    let (ok, v) = pc.json(&["restore", A, "--dry-run", "--map", &map(&tmp.path().join("work"), &tmp.path().join("moved"))]);
    assert!(ok && v["project"] == *new.to_string_lossy() && v["verified"] == false && v["hash"].is_null() && v["protected_until"].is_null(), "{v}");
    assert!(!Path::new(text(&v["path"])).exists());

    let (ok, v) = pc.json(&["restore", A, "--project-dir", new.to_str().unwrap()]);
    let file = PathBuf::from(text(&v["path"]));
    let bytes = std::fs::read(&file).unwrap();
    assert!(ok && v["verified"] == true && v["already_local"] == false && v["files"] == 1 && v["title"] == "alpha question", "{v}");
    assert_eq!(text(&v["hash"]), blake3::hash(&bytes).to_hex().as_str());
    assert_eq!(PathBuf::from(text(&v["dir"])), pc.dir("claude").join(hibernut::agents::claude::project_dir_name(&new.to_string_lossy())));
    assert!(text(&v["resume"]).contains(A) && String::from_utf8(bytes).unwrap().contains(&format!("\"cwd\":{}", json!(new))));
    // Restoring it again writes nothing, but it is just as well checked.
    let (ok, v) = pc.json(&["wake", A]);
    assert!(ok && v["already_local"] == true && v["files"] == 0 && !text(&v["hash"]).is_empty(), "{v}");
}

/// Issue #6: on another computer, a session keeps the title it had.
#[test]
fn a_title_survives_the_move_to_another_computer() {
    let tmp = tempfile::tempdir().unwrap();
    let (a, b) = (Pc::new(tmp.path(), "a"), Pc::new(tmp.path(), "b"));
    let proj = tmp.path().join("work/app");
    std::fs::create_dir_all(&proj).unwrap();
    a.codex(X, &proj, "the first words", 40);
    std::fs::write(a.dir("codex/session_index.jsonl"), format!("{}\n", json!({"id": X, "thread_name": "Rename me later"}))).unwrap();
    let nas = tmp.path().join("nas");
    a.ok(&["dest", "add", "folder", nas.to_str().unwrap(), "--name", "nas"]);
    assert!(a.json(&["backup"]).0);

    b.ok(&["dest", "add", "folder", nas.to_str().unwrap(), "--name", "nas"]);
    let title = |pc: &Pc| text(&pc.json(&["sessions"]).1["items"][0]["meta"]["title"]).to_string();
    assert_eq!(title(&b), "Rename me later");
    let (ok, v) = b.json(&["restore", X]);
    assert!(ok && v["title"] == "Rename me later", "{v}");
    assert_eq!(title(&b), "Rename me later");
    // Also after it was read again, and in the backup made here.
    let file = PathBuf::from(text(&v["path"]));
    let more = format!("{}\n", json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"and more"}]}}));
    std::fs::File::options().append(true).open(&file).unwrap().write_all(more.as_bytes()).unwrap();
    assert_eq!(title(&b), "Rename me later");
    assert!(b.json(&["backup"]).0);
    assert_eq!(title(&b), "Rename me later");
    // A new name given here wins.
    std::fs::write(b.dir("codex/session_index.jsonl"), format!("{}\n", json!({"id": X, "thread_name": "Named here"}))).unwrap();
    assert_eq!(title(&b), "Named here");
    assert_eq!(title(&b), "Named here");
}

/// Nothing is archived automatically before anyone said so.
#[test]
fn automatic_archiving_waits_for_a_choice() {
    let tmp = tempfile::tempdir().unwrap();
    for (n, choose) in [&["init"][..], &["settings", "auto-archive", "30d"], &["settings", "auto-archive", "off"]].into_iter().enumerate() {
        let pc = Pc::new(tmp.path(), &format!("pc{n}"));
        let (_, old) = four(&pc);
        let mut e = pc.engine();
        let r = e.run_scheduled(false, &no_progress).unwrap();
        assert!(r["archive_skipped"] == "onboarding" && r.get("archive").is_none(), "{r}");
        assert!(pc.ok(&["status"]).contains("waiting for your choice"));

        pc.ok(choose);
        assert!(!pc.ok(&["status"]).contains("waiting for your choice"));
        let r = e.run_scheduled(false, &no_progress).unwrap();
        assert!(r.get("archive_skipped").is_none(), "{r}");
        if choose.last() == Some(&"off") {
            assert!(r.get("archive").is_none() && e.cfg.onboarding_done && e.cfg.auto_archive_days.is_none());
            continue;
        }
        assert_eq!(keys(&r["archive"]["archived"]), old);
        // Put back, also as a new session: both are left alone for a while.
        let key = &old[1];
        let copy = e.restore(key, &RestoreOpts { as_new: true, ..Default::default() }).unwrap();
        e.restore(key, &RestoreOpts::default()).unwrap();
        assert!(copy.verified && copy.protected_until.is_some() && copy.key != *key);
        let sel = ArchiveSelect { idle_ms: Some(e.default_idle_ms()), ..Default::default() };
        let picked = e.select_archive(&sel).unwrap();
        assert!(picked.candidates.is_empty() && picked.skipped_grace.len() == 2, "{picked:?}");
        assert!(e.run_scheduled(false, &no_progress).unwrap().get("archive").is_none());
    }
}

/// A round of automatic work goes on after a step that failed.
#[test]
fn a_failed_step_does_not_stop_the_round() {
    let tmp = tempfile::tempdir().unwrap();
    let pc = Pc::new(tmp.path(), "a");
    let (_, old) = four(&pc);
    let nas = tmp.path().join("nas");
    pc.ok(&["dest", "add", "folder", nas.to_str().unwrap(), "--name", "nas"]);
    // Backing up starts, but where backups go says nothing about archiving.
    let r = pc.engine().run_scheduled(false, &no_progress).unwrap();
    assert!(r["archive_skipped"] == "onboarding" && r["backup"]["snapshots"] == 4 && r["sync"][0]["error"].is_null(), "{r}");
    pc.ok(&["settings", "auto-archive", "on"]);
    std::fs::rename(&nas, tmp.path().join("drawer")).unwrap();
    let mut e = pc.engine();
    let r = e.run_scheduled(false, &no_progress).unwrap();
    let failed = r["archive"]["failed"].as_array().unwrap();
    assert!(failed.len() == 3 && failed.iter().all(|f| f["code"] == "destination_unreachable"), "{r}");
    assert_eq!(r["sync"][0]["code"], "destination_unreachable");
    let mut hb = hibernut::scheduler::Heartbeat::default();
    hb.finished(&r, "");
    assert!(hb.last_success == 0 && hb.last_error.contains("nas"), "{hb:?}");
    std::fs::rename(tmp.path().join("drawer"), &nas).unwrap();
    let r = e.run_scheduled(false, &no_progress).unwrap();
    assert_eq!(keys(&r["archive"]["archived"]), old, "{r}");
    hb.finished(&r, "");
    assert!(hb.last_success > 0 && hb.last_error.is_empty(), "{hb:?}");
}

#[test]
fn the_scheduler_is_only_said_to_run_while_it_does() {
    let tmp = tempfile::tempdir().unwrap();
    let pc = Pc::new(tmp.path(), "a");
    pc.ok(&["init"]);
    let off = |st: &Value| st["running"] == false && st["reason"] == "no_scheduler" && st["next_check"].is_null();
    assert!(off(&pc.json(&["status"]).1["scheduler"]));
    assert!(pc.ok(&["status"]).contains("Not running in the background"));
    {
        let web = Server::start(&pc, &["web", "--no-open"]);
        for path in ["/api/overview?scan=0", "/api/settings"] {
            assert!(off(&web.get(path)["scheduler"]), "a window alone runs nothing");
        }
    }
    {
        let daemon = Server::start(&pc, &["daemon"]);
        let mut st = Value::Null;
        for _ in 0..100 {
            st = daemon.get("/api/overview?scan=0")["scheduler"].clone();
            if st["running"] == true {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(st["running"] == true && st["configured_interval_min"] == 10 && st["next_check"].as_i64() > Some(hibernut::util::now_ms()), "{st}");
        assert_eq!(pc.json(&["status"]).1["scheduler"]["running"], true);
        assert!(pc.ok(&["status"]).contains("checks every 10 min"));
        pc.ok(&["settings", "paused", "on"]);
        let st = daemon.get("/api/settings")["scheduler"].clone();
        assert!(st["running"] == true && st["reason"] == "paused" && st["next_check"].is_null(), "{st}");
    }
    assert!(off(&pc.json(&["status"]).1["scheduler"]), "killed, and not said to run for another minute");
}

/// Claude finds a session only in the folder named after the project the way
/// the shell reports it, however it was typed.
#[test]
fn a_new_project_folder_may_be_typed_in_any_way() {
    let tmp = tempfile::tempdir().unwrap();
    let pc = Pc::new(tmp.path(), "a");
    let base = tmp.path();
    let (proj, new) = (folder(base, "work/app"), folder(base, "moved/app"));
    pc.claude(A, &proj, "alpha question", 40);
    assert!(pc.json(&["archive", "--yes"]).0);
    let there = pc.dir("claude").join(hibernut::agents::claude::project_dir_name(&new.to_string_lossy()));
    #[allow(unused_mut)]
    let mut typed = vec![format!("{}/", new.display()), base.join("moved/../moved/app").display().to_string()];
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&new, base.join("link")).unwrap();
        typed.push(base.join("link").display().to_string());
    }
    for dir in typed {
        for args in [["--project-dir".to_string(), dir.clone()], ["--map".to_string(), format!("{}/={dir}", proj.display())]] {
            let (ok, v) = pc.json(&["restore", A, "--as-new", &args[0], &args[1]]);
            assert!(ok && v["project"] == *new.to_string_lossy() && there == Path::new(text(&v["dir"])), "{args:?} {v}");
            assert!(std::fs::read_to_string(text(&v["path"])).unwrap().contains(&format!("\"cwd\":{}", json!(new))), "{args:?}");
        }
    }
    // A second time there is nothing to do, and the receipt says that.
    assert_eq!(pc.json(&["restore", A]).1["already_local"], false);
    let (ok, v) = pc.json(&["restore", A]);
    assert!(ok && v["already_local"] == true && v["woken"] == false && v["files"] == 0 && v["verified"] == true, "{v}");
}

/// Older versions of Antigravity keep a conversation in a `.pb` file, which goes
/// and comes back with the rest of the session. Its text is only for them.
#[test]
fn old_antigravity_conversations_go_and_come_back_whole() {
    let tmp = tempfile::tempdir().unwrap();
    let pc = Pc::new(tmp.path(), "a");
    let app = pc.dir("agy-ide");
    let files = [
        // Nothing but the conversation; with its folder; with a log of what was said.
        put(&app.join(format!("conversations/{A}.pb")), "\u{8}old conversation A", 40),
        put(&app.join(format!("conversations/{B}.pb")), "\u{8}old conversation B", 40),
        put(&app.join(format!("brain/{B}/task.md")), "- [x] the task", 40),
        put(&app.join(format!("conversations/{C}.pb")), "\u{8}old conversation C", 40),
        put(&app.join(format!("brain/{C}/.system_generated/logs/transcript.jsonl")), "{\"type\":\"USER_INPUT\",\"content\":\"readable question\"}\n", 40),
    ];
    let before: Vec<Vec<u8>> = files.iter().map(|f| std::fs::read(f).unwrap()).collect();
    let all = [A, B, C].map(|id| format!("agy-ide:{id}"));
    assert_eq!(keys(&pc.json(&["sessions"]).1["items"]), all);

    let web = Server::start(&pc, &["web", "--no-open"]);
    let cant_be_shown = || {
        for id in [A, B] {
            let raw = web.try_call("GET", &format!("/api/session/agy-ide%3A{id}/transcript"), "").unwrap();
            assert!(raw.starts_with("HTTP/1.1 400") && raw.contains("\"code\":\"old_format\"") && raw.contains("in an old format"), "{raw}");
            let out = pc.run(&["show", id]);
            assert!(!out.status.success() && String::from_utf8_lossy(&out.stderr).contains("in an old format"));
        }
        assert!(pc.ok(&["show", C]).contains("readable question"));
    };
    cant_be_shown();

    let mut e = pc.engine();
    let r = e.archive(&all, ArchiveMode::Keep, false, &no_progress).unwrap();
    assert!(r.archived == all && r.not_archived().next().is_none(), "{r:?}");
    assert!(files.iter().all(|f| !f.exists()), "nothing is left behind");
    e.scan(&no_progress).unwrap();
    assert_eq!(keys(&pc.json(&["sessions", "--archived"]).1["items"]), all);
    cant_be_shown();
    // Not one that is tried again and again to be searched.
    assert_eq!(hibernut::recall::engine_coverage(&e).unwrap().unreadable_sessions, 0);

    for key in &all {
        let r = e.restore(key, &RestoreOpts::default()).unwrap();
        assert!(r.verified && r.resume.is_none() && r.path.contains("conversations") | r.path.contains("transcript"), "{r:?}");
    }
    for (f, was) in files.iter().zip(&before) {
        assert_eq!(&std::fs::read(f).unwrap(), was, "{}", f.display());
    }
    e.scan(&no_progress).unwrap();
    assert!(all.iter().all(|k| e.index.session(k).unwrap().unwrap().state == hibernut::index::State::Local));
    assert!(e.restore(&all[1], &RestoreOpts::default()).unwrap().already_local);

    e.delete(&all[..1], &no_progress).unwrap();
    assert!(!files[0].exists() && files[1].exists());
}

/// A session of `agy` is continued with it, from its project if that is still there.
#[test]
fn a_session_of_the_antigravity_command_line_has_a_command() {
    let tmp = tempfile::tempdir().unwrap();
    let pc = Pc::new(tmp.path(), "a");
    let cli = pc.dir("agy-cli");
    let proj = folder(tmp.path(), "app");
    for id in [A, B] {
        put(&cli.join(format!("brain/{id}/.system_generated/logs/transcript.jsonl")), "{\"type\":\"USER_INPUT\",\"content\":\"question\"}\n", 40);
    }
    let db = rusqlite::Connection::open(cli.join("conversation_summaries.db")).unwrap();
    db.execute_batch("CREATE TABLE conversation_summaries(conversation_id TEXT, title TEXT, preview TEXT, step_count INTEGER, workspace_uris TEXT);").unwrap();
    for (id, dir) in [(A, proj.to_str().unwrap()), (B, "/no/such/project")] {
        db.execute("INSERT INTO conversation_summaries VALUES(?1, 'title', '', 1, ?2)", [id, &json!([format!("file://{dir}")]).to_string()]).unwrap();
    }
    drop(db);
    assert!(pc.json(&["archive", "--yes"]).0);
    let command = |id: &str| pc.json(&["restore", id]).1["resume"].as_str().unwrap().to_string();
    let (here, gone) = (command(A), command(B));
    assert!(here.contains(&format!("agy --resume {A}")) && here.contains(proj.to_str().unwrap()), "{here}");
    assert_eq!(gone, format!("agy --resume {B}"));
}

/// Archiving can take hours. What the user restores in the meantime stays,
/// though its files are as old as before.
#[test]
fn restored_while_archiving_stays() {
    let tmp = tempfile::tempdir().unwrap();
    let pc = Pc::new(tmp.path(), "a");
    let (_, old) = four(&pc);
    let mut e = pc.engine();
    let once = std::sync::Once::new();
    let restore = |stage: &str, _: usize, _: usize, key: &str| {
        if stage == "archive" && key == old[0] {
            once.call_once(|| {
                std::thread::sleep(Duration::from_millis(5));
                let v = pc.engine().index.kv_set(&format!("woken:{}", old[1]), &hibernut::util::now_ms().to_string());
                v.unwrap();
            });
        }
    };
    let rep = e.archive(&old, ArchiveMode::Keep, false, &restore).unwrap();
    assert_eq!(rep.archived, [old[0].clone(), old[2].clone()], "{rep:?}");
    assert!(rep.skipped_grace.len() == 1 && rep.skipped_grace[0].key == old[1] && rep.skipped_grace[0].protected_until.is_some(), "{rep:?}");
    // Asking for it by name after that is a new decision.
    std::thread::sleep(Duration::from_millis(5));
    assert_eq!(e.archive(&old[1..2], ArchiveMode::Keep, false, &no_progress).unwrap().archived, old[1..2]);
}

#[test]
fn a_restore_from_an_unplugged_drive_says_which_one() {
    let tmp = tempfile::tempdir().unwrap();
    let pc = Pc::new(tmp.path(), "a");
    let proj = folder(tmp.path(), "work/app");
    let file = pc.claude(A, &proj, "alpha question", 40);
    let was = std::fs::read(&file).unwrap();
    let usb = tmp.path().join("usb");
    pc.ok(&["dest", "add", "folder", usb.to_str().unwrap(), "--name", "usb"]);
    pc.ok(&["archive", "--yes"]);
    assert!(!file.exists());
    std::fs::rename(&usb, tmp.path().join("drawer")).unwrap();
    for cmd in ["restore", "wake"] {
        let (ok, v) = pc.json(&[cmd, A]);
        assert!(!ok && v["code"] == "destination_unreachable", "{v}");
        assert!(text(&v["error"]).starts_with("This session is stored only in the backup location “usb”"), "{v}");
    }
    assert!(!file.exists());
    // Nor does it pass for an empty conversation, neither to a reader nor to the search index.
    let shown = pc.run(&["show", A]);
    assert!(!shown.status.success() && String::from_utf8_lossy(&shown.stderr).contains("stored only in the backup location “usb”"));
    std::fs::remove_dir_all(pc.dir("home/data/store/memory")).unwrap();
    pc.run(&["semantic", "rebuild"]);
    let m = pc.json(&["semantic", "status"]).1;
    assert_eq!(m["coverage"]["unreadable_sessions"], 1, "{m}");
    std::fs::rename(tmp.path().join("drawer"), &usb).unwrap();
    assert!(pc.ok(&["show", A]).contains("alpha question"));
    assert!(pc.json(&["restore", A]).0);
    assert_eq!(std::fs::read(&file).unwrap(), was);
}
