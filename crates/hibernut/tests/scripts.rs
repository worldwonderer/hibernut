//! hibernut used by scripts and by AI tools over MCP: odd, empty and missing
//! arguments, JSON on failure, and requests that were answered already.

use hibernut::config::{Config, Paths};
use hibernut::engine::Engine;
use serde_json::{json, Value};
use std::io::{BufRead, Write};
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
        let paths = pc.paths();
        let mut cfg = Config::load_or_init(&paths).unwrap();
        cfg.check_updates = false;
        // For `approve`, which uses the library.
        cfg.agents.claude_dir = Some(pc.base.join("claude"));
        cfg.agents.codex_dir = Some(pc.base.join("codex"));
        cfg.agents.agy_cli_dir = Some(pc.base.join("agy-cli"));
        cfg.agents.agy_ide_dir = Some(pc.base.join("agy-ide"));
        cfg.save(&paths).unwrap();
        pc
    }

    fn paths(&self) -> Paths {
        Paths { config_file: self.base.join("home/config.toml"), data_dir: self.base.join("home/data") }
    }

    /// The user saves the recovery key, so archiving may remove originals.
    fn key_saved(&self) {
        Engine::open_at(self.paths()).unwrap().confirm_recovery_key().unwrap();
    }

    /// The user says yes to what an AI was told it asked for. Not with
    /// `hibernut approve`: that takes a terminal.
    fn approve(&self, asked: &str) -> anyhow::Result<String> {
        let id = asked.split_whitespace().nth(2).unwrap().trim_end_matches(':');
        assert!(!self.run(&["approve", id]).status.success(), "nobody at a terminal");
        hibernut::mcp::execute_request(&mut Engine::open_at(self.paths())?, id)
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
            .env("HIBERNUT_SEMANTIC_TEST_EMBEDDER", "0")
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
        self.write(id, text);
        folder(&self.base.join("work/app"))
    }

    /// The same; its file is returned.
    fn write(&self, id: &str, text: &str) -> PathBuf {
        let project = folder(&self.base.join("work/app"));
        let cwd = project.to_string_lossy();
        let line = json!({"type":"user","cwd":cwd,"sessionId":id,"timestamp":"2026-11-01T10:00:00Z","message":{"role":"user","content":text}});
        let p = self.base.join("claude").join(hibernut::agents::claude::project_dir_name(&cwd)).join(format!("{id}.jsonl"));
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, format!("{line}\n")).unwrap();
        std::fs::File::options().write(true).open(&p).unwrap().set_modified(SystemTime::now() - Duration::from_secs(40 * 86_400)).unwrap();
        p
    }

    /// The MCP server, to talk to it for a while.
    fn chat(&self) -> Chat {
        let mut child = self.command(&["mcp"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
        let out = std::io::BufReader::new(child.stdout.take().unwrap());
        Chat { child, out }
    }

    /// Ids as `sessions` shows them.
    fn shown_ids(&self) -> Vec<String> {
        let out = self.ok(&["sessions"]);
        out.lines().take_while(|l| !l.is_empty()).map(|l| l.split_whitespace().next().unwrap().to_string()).collect()
    }

    fn copies(&self, id: &str) -> usize {
        let dirs = std::fs::read_dir(self.base.join("claude")).unwrap().flatten();
        dirs.filter(|d| d.path().join(format!("{id}.jsonl")).exists()).count()
    }
}

struct Chat {
    child: std::process::Child,
    out: std::io::BufReader<std::process::ChildStdout>,
}

impl Chat {
    /// The text one tool call returns.
    fn ask(&mut self, name: &str, args: Value) -> String {
        let call = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":args}});
        writeln!(self.child.stdin.as_mut().unwrap(), "{call}").unwrap();
        let mut line = String::new();
        self.out.read_line(&mut line).unwrap();
        serde_json::from_str::<Value>(&line).unwrap()["result"]["content"][0]["text"].as_str().unwrap().to_string()
    }
}

impl Drop for Chat {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn folder(p: &Path) -> PathBuf {
    std::fs::create_dir_all(p).unwrap();
    if cfg!(windows) { p.components().collect() } else { p.canonicalize().unwrap() }
}

/// A title has up to 120 characters, and a Chinese one takes two columns each:
/// what stands behind it stays in its column, and sentences stay short.
#[test]
fn long_titles_leave_the_columns_alone() {
    use hibernut::util::width;
    let t = tempfile::tempdir().unwrap();
    let pc = Pc::new(t.path(), "pc");
    pc.key_saved();
    pc.session(A, &"把旧的支付服务换成新的，一个订单都不能丢".repeat(20));
    pc.session(B, "Fix the cart");
    let (_, list) = pc.json(&["sessions"]);
    let title = list["items"].as_array().unwrap().iter().find(|r| r["session_id"] == A).unwrap()["meta"]["title"].as_str().unwrap().to_string();
    assert_eq!((title.chars().count(), title.ends_with('…')), (121, true), "{title}");
    // 40 days ago: a date, in English.
    let day = (chrono::Local::now() - chrono::Duration::days(40)).format("%b %-d").to_string();
    for (args, n) in [(&["sessions"][..], 2), (&["archive", "--older-than", "1d", "--dry-run"], 2), (&["search", "把旧的支付服务"], 1), (&["search", "cart"], 1)] {
        let out = pc.ok(args);
        let at: Vec<usize> = out.lines().filter_map(|l| Some(width(&l[..l.find(&day)?]))).collect();
        assert!(at.len() == n && at.iter().all(|a| *a == at[0]), "{args:?}\n{out}");
        // What was found in the text has a line of its own.
        assert!(out.lines().filter(|l| !l.starts_with("    …")).all(|l| width(l) <= 110), "{args:?}\n{out}");
    }
    let (error, text) = pc.tool("search_sessions", json!({"query": "把旧的支付服务"}));
    assert!(!error && text.contains(&title), "an AI gets the whole title: {text}");
    let (error, text) = pc.tool("archive_sessions", json!({"ids": [A, B]}));
    assert!(!error && text.contains("把旧的支付服务") && !text.contains(&title) && width(&text) < 900, "{text}");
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

    pc.key_saved();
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
    pc.key_saved();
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
    let asked = pc.tool("archive_sessions", json!({"ids": [A]})).1;
    assert!(asked.contains("Only the user can approve it"), "{asked}");
    let id = asked.split_whitespace().nth(2).unwrap().trim_end_matches(':').to_string();
    // Not even the newest is meant by no id at all.
    for cmd in ["approve", "deny"] {
        assert!(!pc.run(&[cmd, ""]).status.success());
    }
    assert!(pc.tool("check_request", json!({"request_id": ""})).0);
    pc.approve(&asked).unwrap();
    assert_eq!(pc.copies(A), 0);
    let out = pc.run(&["deny", &id]);
    assert!(!out.status.success() && String::from_utf8_lossy(&out.stderr).contains("approved"));
    assert!(pc.tool("check_request", json!({"request_id": id})).1.contains("Approved and done"));
}

const C: &str = "cccccccc-1111-4222-8333-000000000003";
const D: &str = "dddddddd-1111-4222-8333-000000000004";

#[test]
fn a_session_made_meanwhile_is_found() {
    let t = tempfile::tempdir().unwrap();
    let pc = Pc::new(t.path(), "pc");
    pc.session(A, "alpha");
    let mut ai = pc.chat();
    assert!(ai.ask("search_sessions", json!({})).contains(A));
    pc.session(B, "beta");
    assert!(ai.ask("read_session", json!({"id": &B[..8]})).contains("beta"));
    pc.session(C, "about an ocelot");
    assert!(ai.ask("search_sessions", json!({"query": "ocelot"})).contains(C));
    pc.session(D, "about a narwhal");
    assert!(ai.ask("recall_sessions", json!({"query": "narwhal"})).contains(D));
    // Still not there: said without the whole of a long question.
    let none = ai.ask("recall_sessions", json!({"query": "zyzzyva ".repeat(3000)}));
    assert!(none.contains("4/4 sessions indexed") && none.len() < 600, "{none}");

    // On the command line too.
    for (n, cmd) in ["show", "export", "versions"].into_iter().enumerate() {
        let id = format!("eeeeeeee-1111-4222-8333-00000000000{n}");
        pc.session(&id, "epsilon");
        assert!(pc.ok(&[cmd, &id]).contains("epsilon"));
    }
}

/// A filter that isn't understood must not turn into no filter.
#[test]
fn mcp_refuses_wrong_arguments() {
    let t = tempfile::tempdir().unwrap();
    let pc = Pc::new(t.path(), "pc");
    pc.session(A, "alpha");
    let mut ai = pc.chat();
    for (tool, args, says) in [
        ("recall_sessions", json!({"query": "alpha", "agent": ["claude"]}), "agent must be a single string"),
        ("recall_sessions", json!({"query": "alpha", "project": 5}), "project must be"),
        ("recall_sessions", json!({"query": "alpha", "since_days": 0}), "since_days must be 1 or more"),
        ("recall_sessions", json!({"query": ["alpha"]}), "query must be"),
        ("recall_sessions", json!({"question": "alpha"}), "recall_sessions has no argument question (it takes: agent, limit"),
        ("search_sessions", json!({"query": 5}), "query must be"),
        ("search_sessions", json!({"project": ["x"]}), "project must be"),
        ("search_sessions", json!({"since_days": -3}), "since_days must be 1 or more"),
        ("search_sessions", json!(["alpha"]), "must be a JSON object"),
        ("read_session", json!({"id": A, "include_tools": "yes"}), "include_tools must be true or false"),
        ("read_session", json!({"id": A, "last": 0}), "last must be 1 or more"),
        ("read_session", json!({"id": A, "last": 2, "from": 0}), "from goes with offset"),
        ("restore_session", json!({"id": A, "as_new": 1}), "as_new must be true or false"),
        ("archive_sessions", json!({"older_than_days": 0}), "older_than_days must be 1 or more"),
        ("archive_sessions", json!({"id": A}), "no argument id"),
    ] {
        let text = ai.ask(tool, args.clone());
        assert!(text.contains(says), "{tool} {args}: {text}");
    }
    assert!(ai.ask("read_session", json!({"id": A, "include_tools": "true", "limit": "1", "last": null})).contains("alpha"));
    assert!(pc.ok(&["approve"]).contains("No requests"));
}

#[test]
fn mcp_agrees_only_to_versions_it_follows() {
    let t = tempfile::tempdir().unwrap();
    let pc = Pc::new(t.path(), "pc");
    let version = |v: &str| {
        let ask = json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":v}});
        pc.mcp(&[ask.to_string().as_bytes()])[0]["result"]["protocolVersion"].as_str().unwrap().to_string()
    };
    for v in ["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"] {
        assert_eq!(version(v), v);
    }
    assert_eq!(version("1999-01-01"), "2025-11-25");
    // Several requests in one line, a part of 2025-03-26.
    let r = pc.mcp(&[
        br#"[{"jsonrpc":"2.0","id":1,"method":"ping"},{"jsonrpc":"2.0","method":"notifications/x"},5,{"jsonrpc":"2.0","id":"b","method":"nope"}]"#,
        br#"[{"jsonrpc":"2.0","method":"notifications/x"}]"#,
        br#"{"jsonrpc":"2.0","id":2,"method":"ping"}"#,
    ]);
    assert_eq!(r.len(), 2, "{r:?}");
    assert_eq!((&r[0][0], &r[0][1]["error"]["code"]), (&json!({"jsonrpc":"2.0","id":1,"result":{}}), &json!(-32600)));
    assert_eq!((&r[0][2]["id"], &r[0][2]["error"]["code"], &r[1]["id"]), (&json!("b"), &json!(-32601), &json!(2)));
}

/// What can't work isn't put to the user first.
#[test]
fn mcp_asks_only_for_what_can_work() {
    let t = tempfile::tempdir().unwrap();
    let pc = Pc::new(t.path(), "pc");
    let project = pc.session(A, "alpha");
    pc.key_saved();
    pc.ok(&["archive", A, "--yes"]);
    std::fs::remove_dir(&project).unwrap();
    let mut ai = pc.chat();
    let text = ai.ask("restore_session", json!({"id": A}));
    assert!(text.contains("pass its full path to restore_session as project_dir") && text.contains(&*project.to_string_lossy()) && !text.contains("--"), "{text}");
    let gone = t.path().join("gone").to_string_lossy().to_string();
    assert!(ai.ask("restore_session", json!({"id": A, "project_dir": gone})).contains("does not exist"));
    // One that was just used stays.
    std::fs::File::options().write(true).open(pc.write(B, "beta")).unwrap().set_modified(SystemTime::now()).unwrap();
    let text = ai.ask("archive_sessions", json!({"ids": [B]}));
    assert!(text.contains("No sessions to archive") && text.contains(B) && text.contains("In use"), "{text}");
    assert!(pc.ok(&["approve"]).contains("No requests"));

    let new = folder(&t.path().join("new")).to_string_lossy().to_string();
    let text = ai.ask("restore_session", json!({"id": A, "project_dir": new}));
    let id = text.split_whitespace().nth(2).unwrap().trim_end_matches(':').to_string();
    // It went away before the user said yes.
    std::fs::remove_dir(&new).unwrap();
    assert!(pc.approve(&text).is_err());
    let text = ai.ask("check_request", json!({"request_id": id}));
    assert!(text.contains("make a new request"), "{text}");
    folder(Path::new(&new));
    let text = ai.ask("restore_session", json!({"id": A, "project_dir": new}));
    pc.approve(&text).unwrap();
    assert_eq!(pc.copies(A), 1);

    // With the others left out, what can be done is asked for.
    pc.session(C, "gamma");
    let text = ai.ask("archive_sessions", json!({"ids": [B, C, C]}));
    assert!(text.contains("Archive 1 session(s)") && text.contains("\"gamma\"") && text.contains(&format!("Can't be archived: \n- {B}")), "{text}");
}

/// An archive an AI asked for goes where the others go.
#[test]
fn an_ais_archive_goes_to_the_backup_location() {
    let t = tempfile::tempdir().unwrap();
    let pc = Pc::new(t.path(), "pc");
    pc.session(A, "alpha");
    pc.ok(&["dest", "add", "folder", t.path().join("nas").to_str().unwrap()]);
    pc.key_saved();
    let text = pc.tool("archive_sessions", json!({"ids": [A]})).1;
    pc.approve(&text).unwrap();
    assert_eq!(pc.json(&["sessions"]).1["items"][0]["state"], "moved");
}

/// Whoever is east or west of Greenwich counts by their own calendar.
#[cfg(unix)]
#[test]
fn stats_go_by_local_months() {
    let t = tempfile::tempdir().unwrap();
    let pc = Pc::new(t.path(), "pc");
    let p = pc.write(A, "alpha");
    let text = std::fs::read_to_string(&p).unwrap().replace("2026-11-01T10:00:00Z", "2026-11-01T03:00:00Z");
    std::fs::write(&p, text).unwrap();
    let ask = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"session_stats"}});
    let mut child = pc.command(&["mcp"]).env("TZ", "America/Los_Angeles").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    writeln!(child.stdin.take().unwrap(), "{ask}").unwrap();
    let out = String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap();
    assert!(out.contains("- 2026-10: 1") && !out.contains("2026-11"), "{out}");
}

/// Ids of the same minute start the same in Codex. What is shown can be used.
#[test]
fn ids_can_be_used_as_shown() {
    let t = tempfile::tempdir().unwrap();
    let pc = Pc::new(t.path(), "pc");
    let near = "aaaaaaaa-1191-4222-8333-000000000001";
    for (id, text) in [(A, "alpha"), (near, "omega"), (B, "beta")] {
        pc.session(id, text);
    }
    let mut ids = pc.shown_ids();
    ids.sort();
    assert_eq!(ids, [&A[..12], &near[..12], &B[..8]]);
    assert!(pc.ok(&["show", &near[..12]]).contains("omega"));
    let out = pc.run(&["show", "aaaaaaaa"]);
    let err = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(!out.status.success() && ids[..2].iter().all(|id| err.contains(&format!("  {id}  "))), "{err}");
    let plan = pc.ok(&["archive", "--dry-run"]);
    assert!(ids.iter().all(|id| plan.contains(&format!("  {id}"))), "{plan}");
    assert!(pc.ok(&["search", "omega"]).contains(&format!("{} C", &near[..12])));
    assert!(pc.ok(&["recall", "omega"]).contains(&format!("hibernut show {}\n", &near[..12])));
}

#[test]
fn deleting_nothing_fails() {
    let t = tempfile::tempdir().unwrap();
    let pc = Pc::new(t.path(), "pc");
    std::fs::File::options().write(true).open(pc.write(A, "alpha")).unwrap().set_modified(SystemTime::now()).unwrap();
    let out = pc.run(&["delete", A, "--yes"]);
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    assert_eq!(out.status.code(), Some(1));
    assert!(text.contains("Nothing was deleted") && text.contains(&format!("Skipped (in use): {A} alpha")) && !text.contains('✓'), "{text}");
    // Some of them, and one named twice.
    pc.session(B, "beta");
    let out = pc.run(&["delete", A, B, "--yes"]);
    assert!(out.status.code() == Some(1) && String::from_utf8_lossy(&out.stdout).contains("✓ Deleted 1 session"));
    pc.session(C, "gamma");
    assert!(pc.ok(&["delete", C, &C[..8], "--yes"]).contains("✓ Deleted 1 session"));
    assert_eq!((pc.copies(A), pc.copies(B), pc.copies(C)), (1, 0, 0));
}

#[test]
fn one_folder_is_one_location() {
    let t = tempfile::tempdir().unwrap();
    let pc = Pc::new(t.path(), "pc");
    let nas = t.path().join("nas");
    pc.ok(&["dest", "add", "folder", nas.to_str().unwrap(), "--name", "shelf"]);
    let again = nas.join("..").join("nas");
    for path in [&nas, &again] {
        let out = pc.run(&["dest", "add", "folder", path.to_str().unwrap(), "--name", "other"]);
        assert!(!out.status.success() && String::from_utf8_lossy(&out.stderr).contains("already in use as backup location “shelf”"));
    }
    pc.ok(&["dest", "add", "folder", t.path().join("disk").to_str().unwrap(), "--name", "other"]);
    assert_eq!(pc.ok(&["dest", "list"]).lines().count(), 2);
}

/// What isn't there of a long message is said, wherever it is left out.
#[test]
fn a_shortened_message_says_so() {
    let t = tempfile::tempdir().unwrap();
    let pc = Pc::new(t.path(), "pc");
    let long = |n: usize| format!("{}tailword", "plain words ".repeat(n));
    pc.session(A, &long(300));
    let shown = pc.ok(&["show", A]);
    assert!(shown.contains("[1608 more characters]") && !shown.contains("tailword"), "{shown}");
    assert!(shown.contains(&format!("shown only in part: 1. For all of it: hibernut export {}", &A[..8])));
    let export = pc.ok(&["export", A]);
    assert!(export.contains("tailword") && !export.contains("Too long"));
    // So long that not all of it is read: then the export says so.
    pc.session(B, &long(3000));
    let export = pc.ok(&["export", B]);
    assert!(export.contains("tailword") || export.contains("only the beginning is here: #1."), "{}", &export[..300]);
}

/// The sandbox of an AI tool: no error that reads as if the index was damaged.
#[cfg(unix)]
#[test]
fn without_write_access_it_says_so() {
    use std::os::unix::fs::PermissionsExt;
    let t = tempfile::tempdir().unwrap();
    let pc = Pc::new(t.path(), "pc");
    pc.session(A, "alpha");
    let home = pc.base.join("home");
    let allow = |on: bool| {
        for d in [home.join("data/store"), home.join("data"), home.clone()] {
            if d.is_dir() {
                std::fs::set_permissions(&d, std::fs::Permissions::from_mode(if on { 0o700 } else { 0o500 })).unwrap();
            }
        }
    };
    // Before there is an index, and with one.
    for first in [true, false] {
        allow(false);
        if std::fs::write(home.join("x"), "").is_ok() {
            return; // root may write anywhere
        }
        for args in [&["status"][..], &["recall", "alpha"], &["usage"], &["archive", "--dry-run"], &["init"], &["web", "--no-open"]] {
            let out = pc.run(args);
            let text = String::from_utf8_lossy(&out.stderr);
            assert!(!out.status.success() && text.contains("sandbox") && text.contains("Nothing is damaged"), "{first} {args:?}: {text}");
        }
        assert_eq!(pc.json(&["status"]).1["code"], "no_access");
        allow(true);
        assert!(pc.ok(&["recall", "alpha"]).contains("alpha"));
    }
}

/// Another cause stays what it is, also if an index can't be opened.
#[test]
fn another_error_isnt_about_access() {
    let t = tempfile::tempdir().unwrap();
    let pc = Pc::new(t.path(), "pc");
    std::fs::create_dir_all(pc.base.join("home/data/index.db")).unwrap();
    let out = pc.run(&["status"]);
    let text = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success() && !text.contains("sandbox"), "{text}");
}

/// An AI tool looks things up, if the user lets it. What removes something or
/// opens the backups is the user's.
#[test]
fn an_ai_tool_is_not_the_user() {
    let t = tempfile::tempdir().unwrap();
    let pc = Pc::new(t.path(), "pc");
    let file = pc.write(A, "alpha");
    pc.key_saved();
    let asked = pc.tool("archive_sessions", json!({"ids": [A]})).1;
    let id = asked.split_whitespace().nth(2).unwrap().trim_end_matches(':').to_string();
    let key = t.path().join("key.txt");
    let ai = |args: &[&str]| {
        let out = pc.command(args).env("AI_AGENT", "some-tool").output().unwrap();
        (out.status.success(), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
    };
    for args in [
        &["approve", &id][..],
        &["archive", "--yes"],
        &["archive", A, "--yes", "--json"],
        &["delete", A, "--yes"],
        &["prune"],
        &["key", "export", key.to_str().unwrap()],
        &["key", "show"],
        &["key", "passphrase"],
        &["key", "recover"],
        &["settings", "auto-archive", "7d"],
        &["init"],
    ] {
        let (ok, text) = ai(args);
        assert!(!ok && text.contains("Only the user can do this") && !text.contains("AGE-SECRET"), "{args:?}: {text}");
    }
    assert!(file.exists() && !key.exists());
    for args in [&["recall", "alpha"][..], &["status"], &["archive", "--dry-run"], &["prune", "--dry-run"]] {
        assert!(ai(args).0, "{args:?}");
    }
    // The user turned it off: for the command as for the MCP server.
    pc.ok(&["settings", "ai", "off"]);
    for args in [&["recall", "alpha"][..], &["show", A], &["sessions"], &["settings", "ai", "on"], &[]] {
        let (ok, text) = ai(args);
        assert!(!ok && text.contains("turned AI access off") && !text.contains("alpha"), "{args:?}: {text}");
    }
    assert!(pc.tool("recall_sessions", json!({"query": "alpha"})).1.contains("turned AI access off"));
    assert!(pc.ok(&["recall", "alpha"]).contains("alpha"), "the user still can");
}
