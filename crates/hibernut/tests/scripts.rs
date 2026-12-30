//! hibernut used by scripts and by AI tools over MCP: odd, empty and missing
//! arguments, JSON on failure, and requests that were answered already.

use hibernut::config::{Config, Paths};
use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, SystemTime};

struct Pc {
    base: PathBuf,
}

const A: &str = "aaaaaaaa-1111-4222-8333-000000000001";
const B: &str = "bbbbbbbb-1111-4222-8333-000000000002";

impl Pc {
    fn new(base: &Path, name: &str) -> Pc {
        let pc = Pc { base: base.join(name) };
        for d in ["claude", "codex", "agy-cli", "agy-ide", "models", "home"] {
            std::fs::create_dir_all(pc.base.join(d)).unwrap();
        }
        let paths = Paths { config_file: pc.base.join("home/config.toml"), data_dir: pc.base.join("home/data") };
        let mut cfg = Config::load_or_init(&paths).unwrap();
        cfg.check_updates = false;
        cfg.save(&paths).unwrap();
        pc
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_hibernut"));
        c.args(args)
            .env("HIBERNUT_HOME", self.base.join("home"))
            .env("HIBERNUT_CLAUDE_DIR", self.base.join("claude"))
            .env("HIBERNUT_CODEX_DIR", self.base.join("codex"))
            .env("HIBERNUT_AGY_CLI_DIR", self.base.join("agy-cli"))
            .env("HIBERNUT_AGY_IDE_DIR", self.base.join("agy-ide"))
            .env("HIBERNUT_MODEL_DIR", self.base.join("models"))
            .env("HIBERNUT_MEMORY_TEST_EMBEDDER", "0")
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

    fn json(&self, args: &[&str]) -> (bool, Value) {
        let out = self.run(&[args, &["--json"]].concat());
        let v = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{args:?}: {e}\n{}\n{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)));
        (out.status.success(), v)
    }

    /// Lines sent to the MCP server, and the answers.
    fn mcp(&self, lines: &[&[u8]]) -> Vec<Value> {
        let mut child = self.command(&["mcp"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
        {
            let mut i = child.stdin.take().unwrap();
            for l in lines {
                i.write_all(l).unwrap();
                i.write_all(b"\n").unwrap();
            }
        }
        let out = child.wait_with_output().unwrap();
        String::from_utf8(out.stdout).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }

    /// One tool call: whether it is an error, and its text.
    fn tool(&self, name: &str, args: Value) -> (bool, String) {
        let r = self.mcp(&[json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":args}}).to_string().as_bytes()]);
        (r[0]["result"]["isError"] == true, r[0]["result"]["content"][0]["text"].as_str().unwrap().to_string())
    }

    /// An old session in an existing project folder, which is returned.
    fn session(&self, id: &str, text: &str) -> PathBuf {
        let project = folder(&self.base.join("work/app"));
        let cwd = project.to_string_lossy();
        let line = json!({"type":"user","cwd":cwd,"sessionId":id,"timestamp":"2026-11-01T10:00:00Z","message":{"role":"user","content":text}});
        let p = self.base.join("claude").join(hibernut::agents::claude::project_dir_name(&cwd)).join(format!("{id}.jsonl"));
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, format!("{line}\n")).unwrap();
        std::fs::File::options().write(true).open(&p).unwrap().set_modified(SystemTime::now() - Duration::from_secs(40 * 86_400)).unwrap();
        project
    }

    fn copies(&self, id: &str) -> usize {
        let dirs = std::fs::read_dir(self.base.join("claude")).unwrap().flatten();
        dirs.filter(|d| d.path().join(format!("{id}.jsonl")).exists()).count()
    }
}

fn folder(p: &Path) -> PathBuf {
    std::fs::create_dir_all(p).unwrap();
    if cfg!(windows) { p.components().collect() } else { p.canonicalize().unwrap() }
}

#[test]
fn failures_are_json_too() {
    let t = tempfile::tempdir().unwrap();
    let pc = Pc::new(t.path(), "pc");
    pc.session(A, "alpha");
    for args in [
        &["usage", "--range", "soon"][..],
        &["usage", "--by", "request", "--session", "nope"],
        &["recall", " "],
        &["recall", "x", "--agent", "nope"],
        &["recall", "x", "--since", "99999999999999d"],
        &["archive", "--dry-run", "--older-than", "99999999999999d"],
        // A variable that wasn't set doesn't mean the only session there is.
        &["restore", ""],
        &["archive", "", "--yes"],
    ] {
        let (ok, v) = pc.json(args);
        assert!(!ok && !v["error"].as_str().unwrap().is_empty() && v["code"].is_string(), "{args:?}: {v}");
    }
    assert!(!pc.run(&["delete", "", "--yes"]).status.success());
    assert_eq!(pc.copies(A), 1);
    let (ok, v) = pc.json(&["sessions", "--limit", "0"]);
    assert!(ok && v["total"] == 1 && v["items"] == json!([]), "{v}");
    assert!(pc.ok(&["settings", "old-after"]).trim() == "old-after        30d");
    assert!(!pc.run(&["settings", "nope"]).status.success());
    assert!(!pc.run(&["mcp", "install", "nope", "--dry-run"]).status.success());
}

/// What is here already: the dry run says so as the real one does, and a
/// session restored into another folder isn't written a second time.
#[test]
fn a_session_is_restored_once() {
    let t = tempfile::tempdir().unwrap();
    let pc = Pc::new(t.path(), "pc");
    let old = pc.session(A, "alpha");
    let (ok, v) = pc.json(&["restore", A, "--dry-run"]);
    assert!(ok && v["already_local"] == true && v["dry_run"] == true && v["hash"].is_null(), "{v}");

    pc.ok(&["archive", A, "--yes"]);
    assert_eq!(pc.copies(A), 0);
    let new = folder(&pc.base.join("elsewhere"));
    pc.ok(&["restore", A, "--map", &format!("{}={}", old.display(), new.display())]);
    for args in [&["restore", A, "--dry-run"][..], &["restore", A]] {
        let (ok, v) = pc.json(args);
        assert!(ok && v["already_local"] == true && v["files"] == 0, "{v}");
        assert!(Path::new(v["path"].as_str().unwrap()).exists(), "{v}");
        assert_eq!(pc.copies(A), 1);
    }
    let (ok, v) = pc.json(&["restore", A, "--version", "1"]);
    assert!(!ok && v["error"].as_str().unwrap().contains("--as-new"), "{v}");
    assert_eq!(pc.copies(A), 1);

    // What was skipped is reported by the run as by the dry run.
    pc.session(B, "beta");
    pc.ok(&["archive", B, "--yes"]);
    let plan = pc.json(&["archive", A, B, "--dry-run"]).1;
    let done = pc.json(&["archive", A, B, "--yes"]).1;
    assert_eq!((&plan["archived"], &plan["skipped"]), (&done["archived"], &done["skipped"]));
    assert_eq!(done["skipped"][0]["code"], "already_archived");
}

/// Backups on a drive that isn't there: said by name, and nothing is left behind.
#[test]
fn a_missing_location_is_named() {
    let t = tempfile::tempdir().unwrap();
    let pc = Pc::new(t.path(), "pc");
    pc.session(A, "alpha");
    let nas = t.path().join("nas");
    pc.ok(&["dest", "add", "folder", nas.to_str().unwrap(), "--name", "shelf"]);
    pc.ok(&["archive", A, "--move", "--yes"]);
    let project = std::fs::read_dir(pc.base.join("claude")).unwrap().flatten().next();
    project.into_iter().for_each(|d| std::fs::remove_dir(d.path()).unwrap());
    std::fs::rename(&nas, t.path().join("away")).unwrap();
    for args in [&["restore", A][..], &["restore", A, "--dry-run"]] {
        let (ok, v) = pc.json(args);
        assert!(!ok && v["code"] == "destination_unreachable" && v["error"].as_str().unwrap().contains("shelf"), "{v}");
    }
    assert_eq!(std::fs::read_dir(pc.base.join("claude")).unwrap().count(), 0);
    pc.session(B, "beta");
    let (ok, v) = pc.json(&["archive", B, "--dry-run"]);
    assert!(ok && v["not_connected"] == json!(["shelf"]), "{v}");
    std::fs::rename(t.path().join("away"), &nas).unwrap();
    assert_eq!(pc.json(&["restore", A]).1["verified"], true);
}

#[test]
fn mcp_refuses_what_it_cant_read() {
    let t = tempfile::tempdir().unwrap();
    let pc = Pc::new(t.path(), "pc");
    pc.session(A, "alpha");
    pc.session(B, "beta");
    // Not JSON, not text, not a request: an error each, and the server goes on.
    let r = pc.mcp(&[b"{bad", b"\xff\xfe{", b"[]", br#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#]);
    let codes: Vec<_> = r.iter().map(|v| v["error"]["code"].as_i64()).collect();
    assert_eq!(codes, [Some(-32700), Some(-32700), Some(-32600), None]);

    // "Only this one" must never become "all old ones".
    for args in [json!({"ids": A}), json!({"ids": [5]}), json!({"ids": [""]}), json!({"older_than_days": "soon"})] {
        let (err, text) = pc.tool("archive_sessions", args.clone());
        assert!(err, "{args}: {text}");
    }
    assert!(pc.ok(&["approve"]).contains("No requests"));
    assert!(pc.tool("search_sessions", json!({"agent": "nope"})).0);
    assert!(!pc.tool("search_sessions", json!({"since_days": i64::MAX})).0);
    assert!(pc.tool("read_session", json!({"id": A, "offset": "9"})).1.contains("No more messages"));
}

#[test]
fn an_answered_request_stays_answered() {
    let t = tempfile::tempdir().unwrap();
    let pc = Pc::new(t.path(), "pc");
    pc.session(A, "alpha");
    pc.ok(&["key", "export", t.path().join("key.txt").to_str().unwrap()]);
    let ask = |args: Value| pc.tool("archive_sessions", args).1.split_whitespace().nth(2).unwrap().trim_end_matches(':').to_string();
    let id = ask(json!({"ids": [A]}));
    // Not even the newest is meant by no id at all.
    for cmd in ["approve", "deny"] {
        assert!(!pc.run(&[cmd, ""]).status.success());
    }
    assert!(pc.tool("check_request", json!({"request_id": ""})).0);
    pc.ok(&["approve", &id]);
    assert_eq!(pc.copies(A), 0);
    let out = pc.run(&["deny", &id]);
    assert!(!out.status.success() && String::from_utf8_lossy(&out.stderr).contains("approved"));
    assert!(pc.tool("check_request", json!({"request_id": id})).1.contains("Approved and done"));
}
