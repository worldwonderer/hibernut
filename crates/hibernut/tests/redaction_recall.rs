//! Secrets never get into the index nor out of any surface, and recall finds
//! the right session, says how much it covers and where a passage is.

use hibernut::config::{Config, Destination, DestinationKind, Paths};
use hibernut::engine::{no_progress, ArchiveMode, Engine};
use hibernut::index::{Filter, State};
use hibernut::recall::{self, RecallMode, RecallQuery, RecallResult, ScopedTestEmbedder};
use hibernut::transcript::Role;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_hibernut");

struct World {
    tmp: tempfile::TempDir,
    mem: ScopedTestEmbedder,
    embedder: bool,
}

/// Who said what in a synthetic session.
#[derive(Clone)]
enum Say {
    User(String),
    Ai(String),
    /// A tool call's input and output.
    Tool(String, String),
}
fn user(t: impl Into<String>) -> Say {
    Say::User(t.into())
}
fn ai(t: impl Into<String>) -> Say {
    Say::Ai(t.into())
}
fn tool(call: impl Into<String>, out: impl Into<String>) -> Say {
    Say::Tool(call.into(), out.into())
}

impl World {
    fn new(embedder: bool) -> World {
        std::env::set_var("HIBERNUT_LANG", "en");
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("models")).unwrap();
        let mem = ScopedTestEmbedder::new(tmp.path(), embedder, tmp.path().join("models"));
        World { tmp, mem, embedder }
    }

    fn base(&self) -> &Path {
        self.tmp.path()
    }

    fn paths(&self) -> Paths {
        let home = self.base().join("home");
        Paths { config_file: home.join("config.toml"), data_dir: home.join("data") }
    }

    fn engine(&self, change: impl FnOnce(&mut Config)) -> Engine {
        let paths = self.paths();
        let mut cfg = Config::load_or_init(&paths).unwrap();
        cfg.agents.claude_dir = Some(self.base().join("claude"));
        cfg.agents.codex_dir = Some(self.base().join("codex"));
        cfg.agents.agy_cli_dir = Some(self.base().join("agy-cli"));
        cfg.agents.agy_ide_dir = Some(self.base().join("agy-ide"));
        cfg.in_use_minutes = 0;
        cfg.compression_level = 3;
        cfg.check_updates = false;
        change(&mut cfg);
        cfg.save(&paths).unwrap();
        let mut e = Engine::open_at(paths).unwrap();
        e.confirm_recovery_key().unwrap();
        e
    }

    /// The program itself, unable to see anything outside this folder.
    fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(BIN);
        c.args(args)
            .env("HIBERNUT_HOME", self.base().join("home"))
            .env("HIBERNUT_CLAUDE_DIR", self.base().join("claude"))
            .env("HIBERNUT_CODEX_DIR", self.base().join("codex"))
            .env("HIBERNUT_AGY_CLI_DIR", self.base().join("agy-cli"))
            .env("HIBERNUT_AGY_IDE_DIR", self.base().join("agy-ide"))
            .env("HIBERNUT_MODEL_DIR", self.base().join("models"))
            .env("HIBERNUT_SEMANTIC_TEST_EMBEDDER", if self.embedder { "1" } else { "0" })
            .env("HIBERNUT_LANG", "en");
        c
    }

    fn cli(&self, args: &[&str]) -> String {
        let o = self.cmd(args).output().unwrap();
        assert!(o.status.success(), "{args:?}: {}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    }

    /// One MCP conversation: the text each call returns.
    fn mcp(&self, calls: &[(&str, Value)]) -> Vec<String> {
        let mut child = self.cmd(&["mcp"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
        {
            let mut i = child.stdin.take().unwrap();
            for (n, (name, args)) in calls.iter().enumerate() {
                writeln!(i, "{}", json!({"jsonrpc":"2.0","id":n,"method":"tools/call","params":{"name":name,"arguments":args}})).unwrap();
            }
        }
        let out = child.wait_with_output().unwrap();
        String::from_utf8(out.stdout)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str::<Value>(l).unwrap()["result"]["content"][0]["text"].as_str().unwrap().to_string())
            .collect()
    }

    fn web(&self) -> Web {
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        self.engine(|c| c.web.port = port);
        // Before it starts: both making one would leave two different ones.
        let token = hibernut::web::load_token(&self.paths()).unwrap();
        let child = self.cmd(&["web", "--no-open"]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        let web = Web { child, port, token };
        for _ in 0..400 {
            if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
                return web;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        panic!("the web server didn't start");
    }

    fn claude(&self, id: &str, project: &str, says: &[Say]) -> PathBuf {
        let mut lines = String::new();
        let mut at = 0;
        let mut add = |ty: &str, content: Value| {
            at += 1;
            let ts = format!("2026-12-{:02}T{:02}:{:02}:00Z", 1 + at / 1440, at / 60 % 24, at % 60);
            let mut message = json!({"role": ty, "content": content});
            if ty == "assistant" {
                message["model"] = json!("claude-opus-5-5");
            }
            lines += &format!("{}\n", json!({"type": ty, "cwd": project, "sessionId": id, "timestamp": ts, "message": message}));
        };
        for s in says {
            match s {
                Say::User(t) => add("user", json!(t)),
                Say::Ai(t) => add("assistant", json!([{"type": "text", "text": t}])),
                Say::Tool(call, out) => {
                    add("assistant", json!([{"type": "tool_use", "name": "Bash", "input": {"command": call}}]));
                    add("user", json!([{"type": "tool_result", "content": out}]));
                }
            }
        }
        let dir = self.base().join("claude").join(hibernut::agents::claude::project_dir_name(project));
        write(&dir.join(format!("{id}.jsonl")), &lines)
    }

    fn codex(&self, id: &str, project: &str, says: &[Say]) -> PathBuf {
        let mut lines = format!("{}\n", json!({"timestamp": "2026-12-05T09:00:00Z", "type": "session_meta", "payload": {"id": id, "cwd": project, "model_provider": "openai"}}));
        let mut add = |payload: Value| lines += &format!("{}\n", json!({"timestamp": "2026-12-05T09:00:01Z", "type": "response_item", "payload": payload}));
        for s in says {
            match s {
                Say::User(t) => add(json!({"type": "message", "role": "user", "content": [{"type": "input_text", "text": t}]})),
                Say::Ai(t) => add(json!({"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": t}]})),
                Say::Tool(call, out) => {
                    add(json!({"type": "function_call", "name": "shell", "arguments": json!({"command": ["bash", "-lc", call]}).to_string()}));
                    // As text, and as the list newer versions write.
                    add(json!({"type": "function_call_output", "output": out}));
                    add(json!({"type": "function_call_output", "output": [{"type": "input_text", "text": out}]}));
                }
            }
        }
        write(&self.base().join(format!("codex/sessions/2026/12/05/rollout-2026-12-05T09-00-00-{id}.jsonl")), &lines)
    }

    fn agy(&self, id: &str, says: &[Say]) -> PathBuf {
        let mut lines = String::new();
        for s in says {
            let (ty, text) = match s {
                Say::User(t) => ("USER_INPUT", t),
                Say::Ai(t) => ("PLANNER_RESPONSE", t),
                Say::Tool(_, out) => ("RUN_COMMAND", out),
            };
            lines += &format!("{}\n", json!({"type": ty, "content": text, "created_at": "2026-12-06T09:00:00Z"}));
        }
        write(&self.base().join(format!("agy-ide/brain/{id}/.system_generated/logs/transcript_full.jsonl")), &lines)
    }
}

fn write(p: &Path, text: &str) -> PathBuf {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
    p.to_path_buf()
}

struct Web {
    child: std::process::Child,
    port: u16,
    token: String,
}
impl Drop for Web {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Web {
    fn text(&self, path: &str) -> String {
        let port = self.port;
        let req = format!("GET {path} HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\nCookie: hibernut={}\r\n\r\n", self.token);
        // macOS sometimes resets a loopback connection under load.
        for _ in 0..5 {
            let mut resp = vec![];
            let sent = std::net::TcpStream::connect(("127.0.0.1", port)).and_then(|mut s| {
                s.write_all(req.as_bytes())?;
                s.read_to_end(&mut resp)
            });
            if sent.is_ok() && !resp.is_empty() {
                let resp = String::from_utf8(resp).unwrap();
                let (head, body) = resp.split_once("\r\n\r\n").unwrap();
                assert!(head.contains(" 200 "), "{path}: {resp}");
                return body.to_string();
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("no answer for {path}");
    }
    fn get(&self, path: &str) -> Value {
        serde_json::from_str(&self.text(path)).unwrap()
    }
    /// Until every session can be searched, without asking for it.
    fn wait_covered(&self, sessions: u64) -> Value {
        let t0 = Instant::now();
        loop {
            let o = self.get("/api/overview?scan=0");
            if o["coverage"]["discovered_sessions"] == sessions && o["coverage"]["complete"] == true && o["scanning"]["running"] == false {
                return o;
            }
            assert!(t0.elapsed() < Duration::from_secs(60), "still {}", o["coverage"]);
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

fn enc(q: &str) -> String {
    q.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

fn ask(e: &Engine, q: &str) -> RecallResult {
    e.recall(&RecallQuery { query: q.into(), ..Default::default() }).unwrap()
}

/// 64 hex digits, different for every name.
fn hex(name: &str) -> String {
    blake3::hash(name.as_bytes()).to_hex().to_string()
}

// ------------------------------------------------------------------ Secrets

/// Everything written, cut or shown somewhere at some length.
const CUTS: [usize; 15] = [40, 160, 200, 300, 600, 900, 1350, 2000, 2068, 2100, 4000, 6000, 20_000, 60_000, 200_000];

/// Three sessions full of secrets. Returns pieces of them that must be nowhere.
fn seed_secrets(w: &World) -> Vec<String> {
    let mut gone: Vec<String> = vec![];
    let mut s = |name: &str| {
        let v = hex(name);
        // What is left of one that is cut, whichever end.
        gone.extend([v[..9].to_string(), v[28..38].to_string(), v[55..].to_string()]);
        v
    };
    let forms = vec![
        format!("export AUTH_SECRET={}", s("env")),
        format!("SESSION_SECRET=\"{} with spaces {}\"", s("quoted 1"), s("quoted 2")),
        format!("DB_PASSWORD='{},{};{}'", s("comma 1"), s("comma 2"), s("comma 3")),
        format!("JWT_SECRET = {}", s("spaced")),
        format!("  stripe_secret_key: {}", s("yaml")),
        format!("{{\"clientSecret\": \"{}\"}}", s("json")),
        format!("{{\\\"refresh_token\\\":\\\"{}\\\"}}", s("json in json")),
        format!("deploy --token {} --yes", s("flag")),
        format!("deploy --password={}", s("flag=")),
        format!("curl 'https://api.example.com/v1?access_token={}&page=2'", s("query")),
        format!("curl -H 'Authorization: Bearer {}' https://api.example.com", s("bearer")),
        format!("curl -H 'x-api-key: {}' https://api.example.com", s("header")),
        format!("postgres://app:{}@db.internal:5432/main", s("url")),
        format!("sk-ant-api03-{}", s("anthropic")),
        format!("ghp_{}", &s("github")[..60]),
        format!("数据库密码：{}，记得轮换", s("zh")),
        format!("| ENCRYPTION_KEY | {} |", s("table")),
    ];
    let plain = "MAIL_PASSWORD=hunter2horse\nadmin_password: \"correct horse battery\"\n";
    let long: Vec<Say> = CUTS
        .iter()
        .flat_map(|&n| {
            // A secret on both sides of the cut, in every kind of message.
            let mut at = |who: &str, name: &str| format!("{} {name}={}", "lorem ipsum ".repeat(n / 12 + 1).chars().take(n.saturating_sub(30)).collect::<String>().trim(), s(&format!("{who} {n}")));
            let (u, a, t1, t2) = (at("user", "AUTH_SECRET"), at("ai", "API_TOKEN"), at("call", "DB_PASSWORD"), at("out", "SIGNING_KEY"));
            [user(u), ai(a), tool(t1, t2)]
        })
        .collect();
    let mut first = vec![user(format!("AUTH_SECRET={} breaks the login page", s("title"))), ai(format!("Noted.\n{plain}"))];
    first.extend(forms.iter().map(user));
    first.extend(forms.iter().map(|f| tool(f, format!("ran it\n{f}\ndone"))));
    first.push(ai(forms.join("\n")));
    gone.extend(["hunter2horse", "correct horse battery"].map(String::from));
    w.claude("aaaaaaaa-1111-4222-8333-444444444444", "/w/secrets", &first);
    w.codex("019c0000-1111-7222-8333-444444444444", "/w/secrets", &long);
    w.agy("bbbbbbbb-1111-4222-8333-444444444444", &[&first[..], &long[..]].concat());
    gone
}

#[track_caller]
fn clean(what: &str, text: &str, gone: &[String]) {
    for g in gone {
        if let Some(i) = text.find(g.as_str()) {
            let from = text[..i].char_indices().rev().nth(80).map(|c| c.0).unwrap_or(0);
            panic!("part of a secret ({g}) in {what}: …{}", &text[from..i + g.len()]);
        }
    }
}

#[test]
fn no_part_of_a_secret_is_kept_or_shown() {
    let w = World::new(true);
    let gone = seed_secrets(&w);
    let keys = ["claude:aaaaaaaa-1111-4222-8333-444444444444", "codex:019c0000-1111-7222-8333-444444444444", "agy-ide:bbbbbbbb-1111-4222-8333-444444444444"];
    {
        let mut e = w.engine(|_| ());
        e.backup(None, "manual", &no_progress).unwrap();
        assert!(recall::engine_coverage(&e).unwrap().complete);
    }
    // The program's own index, both ways to list, search and read it.
    for args in [
        &["sessions", "--json"][..],
        &["sessions"],
        &["search", "AUTH_SECRET"],
        &["search", "MAIL_PASSWORD"],
        &["show", "aaaaaaaa", "--tools"],
        &["show", "019c0000", "--tools"],
        &["show", "bbbbbbbb", "--tools"],
        &["export", "bbbbbbbb", "--tools"],
        &["recall", "AUTH_SECRET", "--limit", "50", "--neighbors", "3"],
        &["recall", "password lorem", "--limit", "50", "--json"],
    ] {
        let out = w.cli(args);
        clean(&args.join(" "), &out, &gone);
        assert!(out.contains("***"), "{args:?}: {out}");
    }
    // The name is still there to be found.
    assert!(w.cli(&["search", "AUTH_SECRET"]).contains("AUTH_SECRET=***"));
    let r: Value = serde_json::from_str(&w.cli(&["recall", "MAIL_PASSWORD", "--json"])).unwrap();
    assert!(r["hits"][0]["text"].as_str().unwrap().contains("MAIL_PASSWORD=***"));

    let calls = [
        ("recall_sessions", json!({"query": "AUTH_SECRET", "limit": 30, "neighbors": 3})),
        ("search_sessions", json!({"query": "AUTH_SECRET"})),
        ("search_sessions", json!({})),
        ("read_session", json!({"id": "aaaaaaaa", "include_tools": true, "limit": 400})),
        ("read_session", json!({"id": "019c0000", "include_tools": true, "limit": 400})),
        ("read_session", json!({"id": "bbbbbbbb", "include_tools": true, "limit": 400})),
    ];
    for ((name, args), out) in calls.iter().zip(w.mcp(&calls)) {
        clean(&format!("MCP {name} {args}"), &out, &gone);
        assert!(out.contains("***"), "{name}: {out}");
    }

    let web = w.web();
    web.wait_covered(3);
    let mut pages = vec!["/api/overview".to_string(), "/api/sessions".into(), "/api/recall/suggestions".into(), "/api/projects".into(), "/api/usage/requests".into()];
    pages.extend(["AUTH_SECRET", "MAIL_PASSWORD", "密码", "Authorization"].iter().flat_map(|q| [format!("/api/sessions?q={}", enc(q)), format!("/api/recall?query={}&limit=50&neighbors=3", enc(q))]));
    pages.extend(keys.iter().flat_map(|k| [format!("/api/session/{k}"), format!("/api/session/{k}/transcript"), format!("/api/session/{k}/transcript?tools=true"), format!("/api/session/{k}/export")]));
    for p in &pages {
        clean(p, &web.text(p), &gone);
    }
    assert!(web.text("/api/sessions?q=AUTH_SECRET").contains("AUTH_SECRET=***"));
    drop(web);

    // Nor anywhere in the files, used pages or not.
    for f in ["index.db", "index.db-wal"] {
        let raw = std::fs::read(w.paths().data_dir.join(f)).unwrap_or_default();
        clean(f, &String::from_utf8_lossy(&raw), &gone);
    }
    // What another computer gets.
    let e = w.engine(|_| ());
    let packs = e.store.local.list("memory").unwrap();
    assert_eq!(packs.len(), 3);
    for k in packs {
        let sealed = e.store.local.get(&k).unwrap();
        assert!(sealed.starts_with(b"age-encryption.org/v1"));
        clean(&k, &String::from_utf8_lossy(&e.store.open_recall_pack(&sealed).unwrap()), &gone);
    }
}

/// Titles and folders come from other places than the messages.
#[test]
fn titles_and_folders_are_masked_too() {
    let w = World::new(false);
    let secrets: Vec<String> = ["custom", "codex", "folder"].iter().map(|n| hex(n)).collect();
    let id = "aaaaaaaa-1111-4222-8333-444444444444";
    let p = w.claude(id, &format!("/w/token={}/app", secrets[2]), &[user("a question"), ai("an answer")]);
    let mut lines = std::fs::read_to_string(&p).unwrap();
    lines += &format!("{}\n", json!({"type": "custom-title", "customTitle": format!("Rotate AUTH_SECRET={}", secrets[0]), "sessionId": id}));
    write(&p, &lines);
    let codex = "019c0000-1111-7222-8333-444444444444";
    w.codex(codex, "/w/x", &[user("another question"), ai("another answer")]);
    write(&w.base().join("codex/session_index.jsonl"), &format!("{}\n", json!({"id": codex, "thread_name": format!("DB_PASSWORD={}", secrets[1])})));
    let mut e = w.engine(|_| ());
    e.backup(None, "manual", &no_progress).unwrap();
    assert!(e.index.session(&format!("claude:{id}")).unwrap().unwrap().meta.title.contains("AUTH_SECRET=***"));
    // From the backup's own list, too, as after losing the index. (The folder is
    // part of the paths files are put back to, so there it has to stay.)
    drop(e);
    let gone: Vec<String> = secrets.iter().map(|s| s[..9].to_string()).collect();
    for round in ["backup", "reindex"] {
        for f in ["index.db", "index.db-wal"] {
            clean(&format!("{f} after {round}"), &String::from_utf8_lossy(&std::fs::read(w.paths().data_dir.join(f)).unwrap_or_default()), &gone[..2]);
        }
        for f in ["index.db", "index.db-wal", "index.db-shm"] {
            let _ = std::fs::remove_file(w.paths().data_dir.join(f));
        }
        w.engine(|_| ()).reindex(&no_progress).unwrap();
    }
    let shown = [w.cli(&["show", "aaaaaaaa"]), w.cli(&["sessions", "--json"]), w.cli(&["recall", "question"])].join("\n");
    clean("the command line", &shown, &gone);
}

/// Another computer gets every version's text; only the latest counts, in
/// whatever order they arrive.
#[test]
fn an_older_versions_text_never_stands_in_for_the_latest() {
    let w = World::new(false);
    let id = "aaaaaaaa-1111-4222-8333-444444444444";
    let mut e = w.engine(|_| ());
    let mut packs = vec![];
    for (i, word) in ["aardvark", "buffalo"].iter().enumerate() {
        w.claude(id, "/w/x", &[user("which animal"), ai(format!("the {word} {}", "x".repeat(i)))]);
        e.backup(None, "manual", &no_progress).unwrap();
        for k in e.store.local.list("memory").unwrap() {
            if !packs.iter().any(|(p, _)| *p == k) {
                packs.push((k.clone(), e.store.local.get(&k).unwrap()));
            }
        }
    }
    assert_eq!(packs.len(), 2);
    let latest = e.index.session(&format!("claude:{id}")).unwrap().unwrap().snapshot;
    packs.sort_by_key(|(k, _)| recall::pack_snapshot_id(k) == latest);
    e.index.conn.execute_batch("DELETE FROM memory_sources; INSERT INTO memory_fts(memory_fts) VALUES('delete-all'); DELETE FROM memory_chunks; DELETE FROM kv WHERE k LIKE 'mem-imported:%'").unwrap();
    for (k, sealed) in &packs {
        recall::import_encrypted_pack(&e, k, sealed).unwrap();
    }
    assert!(ask(&e, "animal").hits[0].text.contains("buffalo"));
}

/// `search` reads the full text of a session that is only in the backup, also
/// after the index was lost.
#[test]
fn a_lost_index_finds_put_away_sessions_again() {
    let w = World::new(false);
    let id = "aaaaaaaa-1111-4222-8333-444444444444";
    w.claude(id, "/w/x", &[user("first question"), ai("the wombat did it"), user("thanks"), ai("welcome")]);
    let mut e = w.engine(|_| ());
    e.backup(None, "manual", &no_progress).unwrap();
    e.archive(&[format!("claude:{id}")], ArchiveMode::Keep, false, &no_progress).unwrap();
    drop(e);
    for f in ["index.db", "index.db-wal", "index.db-shm"] {
        let _ = std::fs::remove_file(w.paths().data_dir.join(f));
    }
    let mut e = w.engine(|_| ());
    e.reindex(&no_progress).unwrap();
    recall::catch_up(&e, Duration::from_secs(60), || true).unwrap();
    assert_eq!(ask(&e, "wombat").hits.len(), 1);
    assert_eq!(e.index.list_sessions(&Filter { query: Some("wombat".into()), ..Default::default() }).unwrap().1, 1);
}

/// A conversation that goes on is read again and again. Passages that are the
/// same stay, with their vectors; the rest is as if it was indexed at once.
#[test]
fn a_growing_session_only_writes_what_is_new() {
    let w = World::new(true);
    let id = "aaaaaaaa-1111-4222-8333-444444444444";
    let mut says: Vec<Say> = (0..40).flat_map(|i| [user(format!("question {i} about module{i}")), ai(format!("module{i}: {}", "it is fine because of the checkpoint. ".repeat(30)))]).collect();
    let mut e = w.engine(|_| ());
    let index = |e: &mut Engine, says: &[Say]| {
        w.claude(id, "/w/x", says);
        e.scan(&no_progress).unwrap();
        e.semantic_backfill(None, &no_progress).unwrap()
    };
    let rows = |e: &Engine| -> Vec<(i64, String, i64, i64)> {
        let mut st = e.index.conn.prepare("SELECT c.id, c.body, v.rowid, c.ts FROM memory_chunks c JOIN memory_vectors v ON v.chunk_id=c.id ORDER BY c.chunk_idx").unwrap();
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).unwrap();
        rows.map(Result::unwrap).collect()
    };
    let terms = |e: &Engine| -> Vec<(String, i64, i64)> {
        let mut st = e.index.conn.prepare("SELECT term, doc, cnt FROM memory_fts_terms ORDER BY 1").unwrap();
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
        rows.map(Result::unwrap).collect()
    };
    index(&mut e, &says);
    let first = rows(&e);
    assert!(first.len() > 20);
    says.extend([user("and the wombat?"), ai("The wombat did it.")]);
    let rep = index(&mut e, &says);
    assert!(rep.chunks_written <= 2 && rep.chunks_embedded == rep.chunks_written, "{rep:?}");
    let grown = rows(&e);
    assert_eq!(first[..first.len() - 1], grown[..first.len() - 1]);
    assert!(ask(&e, "wombat").hits[0].text.contains("The wombat did it"));
    let st = e.semantic_status().unwrap();
    assert_eq!((st.embedded_sessions, st.embedded_chunks, st.total_chunks), (1, grown.len() as u64, grown.len() as u64));

    // Something else in the middle, and shorter.
    says[30] = user("a question about gardening instead");
    says.truncate(60);
    index(&mut e, &says);
    assert!(ask(&e, "wombat").hits.iter().all(|h| !h.text.contains("wombat")) && ask(&e, "gardening").hits[0].text.contains("gardening instead"));
    let (now, words) = (rows(&e), terms(&e));
    assert!(now[0] == first[0] && now.len() < first.len());
    let rep = e.semantic_rebuild(&no_progress).unwrap();
    assert_eq!((rep.indexed_sessions, rep.chunks_written, rep.chunks_embedded), (1, now.len(), now.len()));
    assert_eq!(terms(&e), words);
    assert_eq!(rows(&e).into_iter().map(|r| (r.1, r.3)).collect::<Vec<_>>(), now.into_iter().map(|r| (r.1, r.3)).collect::<Vec<_>>());
}

/// A session with very many passages, as `says` has them.
fn long_session(turns: usize) -> Vec<Say> {
    (0..turns).flat_map(|i| [user(format!("question {i} about module{i}")), ai(format!("module{i}: {}", "it is fine because of the checkpoint. ".repeat(40)))]).collect()
}

/// Making vectors can be stopped within a session, and goes on where it was.
#[test]
fn a_long_session_gets_its_vectors_bit_by_bit() {
    let w = World::new(true);
    w.claude(&numbered(1), "/w/x", &long_session(200));
    let mut e = w.engine(|_| ());
    e.scan(&no_progress).unwrap();
    let rep = recall::read_texts(&mut e, &no_progress).unwrap();
    let total = rep.chunks_written;
    assert!(total > 150, "{total}");
    assert_eq!((rep.indexed_sessions, rep.chunks_embedded, rep.remaining_sessions), (1, 0, 1));

    // hibernut is closed after the first few.
    let asked = std::cell::Cell::new(0);
    let rep = recall::embed(&mut e, &|| asked.replace(asked.get() + 1) < 1).unwrap();
    let first = rep.chunks_embedded;
    assert!(first > 0 && first < total && !rep.paused && rep.remaining_sessions == 1, "{rep:?}");
    let st = e.semantic_status().unwrap();
    assert_eq!((st.embedded_sessions, st.embedded_chunks as usize), (0, first));
    drop(e);

    // Started again, and then paused on the way: both settings are heeded.
    let mut e = w.engine(|_| ());
    let seen = std::sync::Mutex::new(vec![]);
    let other = w.engine(|_| ());
    let rep = e
        .semantic_backfill(None, &|stage, done, all, _| {
            seen.lock().unwrap().push((stage.to_string(), done, all));
            if done > 0 {
                let c = rusqlite::Connection::open(w.paths().data_dir.join("index.db")).unwrap();
                c.execute("INSERT OR REPLACE INTO kv(k, v) VALUES('memory_paused', '1')", []).unwrap();
            }
        })
        .unwrap();
    assert!(rep.paused && rep.chunks_embedded == first && rep.remaining_sessions == 1, "{rep:?}");
    assert_eq!(seen.into_inner().unwrap(), [("embed".to_string(), 0, total - first), ("embed".to_string(), first, total - first)]);
    assert!(recall::paused(&other).unwrap());

    // Asked for all the same, the rest is done, and nothing twice.
    let rep = e.semantic_backfill(None, &no_progress).unwrap();
    assert_eq!((rep.chunks_embedded, rep.indexed_sessions, rep.remaining_sessions, rep.paused), (total - 2 * first, 1, 0, false));
    let st = e.semantic_status().unwrap();
    assert_eq!((st.embedded_sessions, st.embedded_chunks as usize, st.unembedded_sessions), (1, total, 0));
}

/// A backup keeps others waiting: it doesn't make the vectors of a whole library.
#[test]
fn a_backup_leaves_most_vectors_for_later() {
    let w = World::new(true);
    w.claude(&numbered(1), "/w/x", &long_session(600));
    let mut e = w.engine(|_| ());
    e.backup(None, "manual", &no_progress).unwrap();
    let st = e.semantic_status().unwrap();
    assert!(st.total_chunks > 400 && st.embedded_chunks > 0 && st.embedded_chunks < 350, "{st:?}");
    assert_eq!((st.pending_sessions, st.embedded_sessions, e.store.local.list("memory").unwrap().len()), (0, 0, 0));
    let rep = recall::embed(&mut e, &|| true).unwrap();
    assert_eq!((rep.chunks_embedded as u64, rep.packs_written), (st.total_chunks - st.embedded_chunks, 1));
}

/// `search` covers all of a session, however much is said and shown in it.
#[test]
fn search_reads_long_sessions_to_the_end() {
    let w = World::new(false);
    let says: Vec<Say> = (0..300).flat_map(|i| [user(format!("question {i}")), ai(format!("answer {i} {}", "很長的說明 with details, ".repeat(400)))]).chain([user("and the wombat?"), ai("It did it.")]).collect();
    w.claude(&numbered(1), "/w/x", &says);
    let mut e = w.engine(|_| ());
    e.scan(&no_progress).unwrap();
    let find = |e: &Engine, q: &str| e.index.list_sessions(&Filter { query: Some(q.into()), ..Default::default() }).unwrap().1;
    assert_eq!((find(&e, "wombat"), find(&e, "很长的说明")), (1, 1));
    // Also once it is only read from its archive.
    e.archive(&[format!("claude:{}", numbered(1))], ArchiveMode::Keep, false, &no_progress).unwrap();
    e.semantic_rebuild(&no_progress).unwrap();
    assert_eq!(find(&e, "wombat"), 1);
}

#[test]
fn recall_finds_both_chinese_scripts() {
    let w = World::new(false);
    w.claude(&numbered(1), "/w/x", &[user("怎么做备份"), ai("備份之前先驗證資料，備份之後再測試還原。")]);
    w.claude(&numbered(2), "/w/x", &[user("別的問題"), ai("这里说的是网络设置。")]);
    let mut e = w.engine(|_| ());
    e.scan(&no_progress).unwrap();
    e.semantic_backfill(None, &no_progress).unwrap();
    for (q, id, forms) in [("验证", 1, vec!["驗證"]), ("驗證", 1, vec![]), ("測試還原", 1, vec![]), ("测试还原", 1, vec!["測試還原"]), ("網絡設置", 2, vec!["网络设置"])] {
        let r = ask(&e, q);
        assert_eq!(r.hits.iter().map(|h| h.session_id.clone()).collect::<Vec<_>>(), [numbered(id)], "{q}");
        // As typed, and as this passage writes it, for marking it.
        assert_eq!((&r.hits[0].matched.exact, &r.hits[0].matched.forms), (&vec![q.to_string()], &forms.iter().map(|f| f.to_string()).collect()), "{q}");
    }
    assert!(ask(&e, "备份").hits[0].text.contains("備份之前先驗證"));
}

/// Sessions that are archived come back from their packs: they count too.
#[test]
fn rebuilding_says_how_much_there_is() {
    let w = World::new(false);
    for i in 0..3 {
        w.claude(&numbered(i), "/w/x", &[user(format!("question {i}")), ai("yes")]);
    }
    let mut e = w.engine(|_| ());
    e.backup(None, "manual", &no_progress).unwrap();
    e.archive(&[0, 1].map(|i| format!("claude:{}", numbered(i))), ArchiveMode::Keep, false, &no_progress).unwrap();
    let rep = e.semantic_rebuild(&no_progress).unwrap();
    let st = e.semantic_status().unwrap();
    assert_eq!((rep.indexed_sessions, rep.chunks_written as u64, rep.remaining_sessions), (3, st.total_chunks, 0));
    assert!(st.total_chunks >= 3 && st.index_bytes >= std::fs::metadata(e.paths.index_db()).unwrap().len());
}

/// Deleted for good means that nothing of it can be read in the index.
#[test]
fn a_deleted_session_leaves_nothing_in_the_index() {
    let w = World::new(false);
    let said = "The zebra crossing was painted purple overnight";
    w.claude(&numbered(1), "/w/x", &[user("what happened"), ai(said)]);
    w.claude(&numbered(2), "/w/x", &[user("something else"), ai("Nothing was painted.")]);
    let mut e = w.engine(|_| ());
    e.backup(None, "manual", &no_progress).unwrap();
    e.semantic_backfill(None, &no_progress).unwrap();
    let on_disk = || ["index.db", "index.db-wal"].map(|f| String::from_utf8_lossy(&std::fs::read(w.paths().data_dir.join(f)).unwrap_or_default()).into_owned()).concat();
    assert!(on_disk().contains(said));
    let mut other = w.engine(|_| ());
    let rep = other.delete(&[format!("claude:{}", numbered(1))], &no_progress).unwrap();
    assert_eq!(rep.deleted.len(), 1, "{rep:?}");
    drop(other);
    assert!(!on_disk().contains("zebra") && !on_disk().contains("purple"));
    let left: i64 = e.index.conn.query_row("SELECT COUNT(*) FROM memory_fts_terms WHERE term IN ('zebra', 'purple')", [], |r| r.get(0)).unwrap();
    assert_eq!(left, 0);
    assert_eq!(ask(&e, "painted").hits.len(), 1);
}

/// With masking off the person sees their own conversation as it is; what is
/// kept for search stays masked.
#[test]
fn masking_can_be_off_for_reading_only() {
    let w = World::new(false);
    let secret = hex("mine");
    w.claude("aaaaaaaa-1111-4222-8333-444444444444", "/w/x", &[user("why does it fail"), ai(format!("Because of AUTH_SECRET={secret}"))]);
    w.engine(|c| c.ai.mask_secrets = false).scan(&no_progress).unwrap();
    assert!(w.cli(&["show", "aaaaaaaa"]).contains(&secret));
    assert!(w.mcp(&[("read_session", json!({"id": "aaaaaaaa"}))])[0].contains(&secret));
    assert!(!w.cli(&["export", "aaaaaaaa"]).contains(&secret));
    assert!(w.cli(&["export", "aaaaaaaa", "--no-mask"]).contains(&secret));
    let web = w.web();
    web.wait_covered(1);
    let page = "/api/session/claude:aaaaaaaa-1111-4222-8333-444444444444/transcript";
    assert!(web.text(page).contains(&secret));
    assert!(!web.text("/api/recall?query=AUTH_SECRET").contains(&secret));
    assert!(!web.text("/api/sessions?q=AUTH_SECRET").contains(&secret));
    drop(web);
    for f in ["index.db", "index.db-wal"] {
        clean(f, &String::from_utf8_lossy(&std::fs::read(w.paths().data_dir.join(f)).unwrap_or_default()), std::slice::from_ref(&secret));
    }
    w.engine(|c| c.ai.mask_secrets = true);
    let web = w.web();
    assert!(!web.text(page).contains(&secret[..8]));
}

#[test]
fn a_recall_pack_of_another_format_is_ignored() {
    let w = World::new(false);
    w.claude("aaaaaaaa-1111-4222-8333-444444444444", "/w/x", &[user("what is this about"), ai("Only a test.")]);
    let mut e = w.engine(|_| ());
    e.backup(None, "manual", &no_progress).unwrap();
    let me = e.cfg.device_id.clone();
    for (n, plain) in [&br#"{"format":99,"chunks":"not a list"}"#[..], br#"{"key":"x"}"#, b"[1,2]", b"not json"].iter().enumerate() {
        let id = format!("{n}snapshot-other");
        e.store.write_recall_pack(&me, &id, plain).unwrap();
        let key = format!("memory/{me}/{id}");
        let sealed = e.store.local.get(&key).unwrap();
        assert!(!recall::import_encrypted_pack(&e, &key, &sealed).unwrap());
    }
    e.reindex(&no_progress).unwrap();
    e.semantic_rebuild(&no_progress).unwrap();
    assert_eq!(ask(&e, "only a test").hits.len(), 1);
}

// ------------------------------------------------------------------ Coverage

fn numbered(n: usize) -> String {
    format!("cccccccc-1111-4222-8333-{n:012}")
}

/// Opening the window is enough for all 30 sessions to become searchable, and
/// every place says the same about it.
#[test]
fn thirty_sessions_are_covered_without_asking() {
    let w = World::new(true);
    for i in 0..29 {
        w.claude(&numbered(i), "/w/lib", &[user(format!("question about module{i}")), ai(format!("module{i} is fine")), tool("ls", "a\nb")]);
    }
    // Nothing in it to read: done, too.
    w.claude(&numbered(29), "/w/lib", &[]);
    let web = w.web();
    let o = web.wait_covered(30);
    let c = &o["coverage"];
    assert_eq!((c["fts_indexed_sessions"].as_u64(), c["pending_sessions"].as_u64()), (Some(30), Some(0)));
    let r = web.get("/api/recall?query=module17");
    assert_eq!(r["hits"][0]["session_id"], numbered(17));
    for (what, v) in [("overview", web.get("/api/overview?scan=0")), ("status", web.get("/api/semantic/status")), ("recall", r)] {
        // Vectors are still being added.
        for k in ["discovered_sessions", "fts_indexed_sessions", "pending_sessions", "unreadable_sessions", "complete"] {
            assert_eq!(v["coverage"][k], c[k], "{what} {k}");
        }
    }
    drop(web);
    let status: Value = serde_json::from_str(&w.cli(&["semantic", "status", "--json"])).unwrap();
    let recall: Value = serde_json::from_str(&w.cli(&["recall", "module3", "--json"])).unwrap();
    assert_eq!(status["coverage"], recall["coverage"]);
    assert_eq!(status["coverage"]["fts_indexed_sessions"], 30);
    assert_eq!(status["indexed_sessions"], 30);
}

/// The first search from a terminal covers a small library in full.
#[test]
fn a_cold_search_covers_everything() {
    let w = World::new(false);
    for i in 0..40 {
        w.claude(&numbered(i), "/w/lib", &[user(format!("question about module{i}")), ai(format!("module{i} is fine"))]);
    }
    let r: Value = serde_json::from_str(&w.cli(&["recall", "module39", "--json"])).unwrap();
    assert_eq!(r["coverage"], json!({"discovered_sessions": 40, "fts_indexed_sessions": 40, "pending_sessions": 0, "embedded_sessions": 0, "unreadable_sessions": 0, "complete": true}));
    assert_eq!(r["hits"][0]["session_id"], numbered(39));
    assert_eq!(r["mode"], "bm25");
}

/// Sessions made since the last look count at once; paused, nothing is read and
/// the answer says how much is missing.
#[test]
fn new_sessions_count_and_pausing_holds_everywhere() {
    let w = World::new(false);
    let coverage = || serde_json::from_str::<Value>(&w.cli(&["recall", "module", "--json"])).unwrap()["coverage"].clone();
    let add = |i| w.claude(&numbered(i), "/w/lib", &[user(format!("question about module{i}")), ai("it is fine")]);
    add(0);
    assert_eq!((&coverage()["discovered_sessions"], &coverage()["complete"]), (&json!(1), &json!(true)));
    add(1);
    assert_eq!((&coverage()["discovered_sessions"], &coverage()["complete"]), (&json!(2), &json!(true)));
    w.engine(|_| ()).index.kv_set(recall::PAUSED, "1").unwrap();
    add(2);
    assert_eq!((&coverage()["discovered_sessions"], &coverage()["pending_sessions"]), (&json!(3), &json!(1)));
    assert!(w.cli(&["recall", "module0"]).contains("only 2/3 sessions indexed"));
    assert!(w.mcp(&[("recall_sessions", json!({"query": "module0"}))])[0].contains("only 2/3 sessions"));
    let status: Value = serde_json::from_str(&w.cli(&["semantic", "status", "--json"])).unwrap();
    assert_eq!(status["paused"], true);
}

#[test]
fn coverage_says_what_is_left_and_always_completes() {
    let w = World::new(true);
    let files: Vec<_> = (0..4).map(|i| w.claude(&numbered(i), "/w/lib", &[user(format!("question about module{i}")), ai(format!("module{i} is fine"))])).collect();
    // The most recent come first, so the one that will be gone comes last.
    let hour_ago = std::time::SystemTime::now() - Duration::from_secs(3600);
    std::fs::File::options().append(true).open(&files[0]).unwrap().set_modified(hour_ago).unwrap();
    let mut e = w.engine(|_| ());
    e.scan(&no_progress).unwrap();
    let c = |e: &Engine| recall::engine_coverage(e).unwrap();
    assert_eq!((c(&e).discovered_sessions, c(&e).pending_sessions, c(&e).complete), (4, 4, false));
    assert_eq!(recall::suggestions(&e).unwrap(), []);
    // One is gone before it was read, and there is no backup of it.
    std::fs::remove_file(&files[0]).unwrap();
    let mut left = 3;
    recall::catch_up(&e, Duration::from_secs(60), || {
        left -= 1;
        left >= 0
    })
    .unwrap();
    assert_eq!((c(&e).fts_indexed_sessions, c(&e).pending_sessions), (3, 1));
    recall::catch_up(&e, Duration::from_secs(60), || true).unwrap();
    assert_eq!((c(&e).fts_indexed_sessions, c(&e).unreadable_sessions, c(&e).embedded_sessions, c(&e).complete), (4, 1, 0, true));
    assert_eq!(recall::catch_up(&e, Duration::from_secs(60), || true).unwrap(), 0, "it isn't tried again at once");

    // No vectors yet: this is a search by text, and says so.
    let r = ask(&e, "module2");
    assert_eq!((r.mode, r.searched_sessions, r.searched_embedded_sessions), (RecallMode::Bm25, 4, 0));
    assert!(r.hits[0].semantic_score.is_none());
    e.semantic_backfill(Some(1), &no_progress).unwrap();
    let r = ask(&e, "module2");
    assert_eq!((r.mode, r.searched_embedded_sessions, r.coverage.embedded_sessions), (RecallMode::Hybrid, 1, 1));
    // Filtered down to sessions without vectors, it is by text again.
    let embedded: String = e.index.conn.query_row("SELECT key FROM memory_sources WHERE model_id<>''", [], |r| r.get(0)).unwrap();
    let other = (1..4).map(|i| format!("claude:{}", numbered(i))).find(|k| *k != embedded).unwrap();
    e.index.conn.execute("UPDATE sessions SET project='/w/other' WHERE key=?", [&other]).unwrap();
    let r = e.recall(&RecallQuery { query: "module".into(), project_exact: Some("/w/other".into()), ..Default::default() }).unwrap();
    assert_eq!((r.mode, r.searched_sessions, r.searched_embedded_sessions), (RecallMode::Bm25, 1, 0));
    e.semantic_backfill(None, &no_progress).unwrap();
    assert_eq!(e.semantic_status().unwrap().unembedded_sessions, 0);

    // A changed session is pending until it is read again.
    w.claude(&numbered(1), "/w/lib", &[user("something else entirely"), ai("now about gardening")]);
    e.scan(&no_progress).unwrap();
    assert_eq!((c(&e).pending_sessions, c(&e).complete), (1, false));
    recall::catch_up(&e, Duration::from_secs(60), || true).unwrap();
    assert_eq!(ask(&e, "gardening").hits[0].session_id, numbered(1));
    // Without the model there is nothing to add vectors to.
    w.mem.set_test_embedder(false, w.base().join("models"));
    assert_eq!(e.semantic_status().unwrap().unembedded_sessions, 0);
}

// ------------------------------------------------------------------ Where a passage is

#[test]
fn messages_keep_their_place_whatever_is_shown() {
    let w = World::new(false);
    let id = "dddddddd-1111-4222-8333-444444444444";
    let filler = "background noise about nothing much ".repeat(45);
    let says = [
        user("first question"),
        ai(filler.clone()),
        tool("cargo test", "test result: ok"),
        ai("tests pass"),
        user("second question"),
        user("with a second part"),
        ai(filler.clone()),
        tool("git log", "commit 1234 refactor"),
        ai("The flux capacitor needs 1.21 gigawatts."),
    ];
    w.claude(id, "/w/place", &says);
    let mut e = w.engine(|_| ());
    e.backup(None, "manual", &no_progress).unwrap();
    let key = format!("claude:{id}");
    let version = e.index.latest_snapshot("claude", id).unwrap().unwrap().id;
    let check = |page: &str| {
        let web = w.web();
        web.wait_covered(1);
        let all = web.get(&format!("{page}{}tools=true", if page.contains('?') { "&" } else { "?" }));
        // The two user messages in a row are one; calls and outputs each their own.
        let roles: Vec<&str> = all["turns"].as_array().unwrap().iter().map(|t| t["role"].as_str().unwrap()).collect();
        assert_eq!(roles, ["user", "assistant", "tool", "tool", "assistant", "user", "assistant", "tool", "tool", "assistant"]);
        assert_eq!((&all["messages_total"], &all["turns_total"]), (&json!(10), &json!(2)));
        for (i, t) in all["turns"].as_array().unwrap().iter().enumerate() {
            assert_eq!((&t["index"], &t["turn"]), (&json!(i), &json!(if i < 5 { 1 } else { 2 })));
        }
        let some = web.get(page);
        assert_eq!((&some["messages_total"], &some["turns_total"]), (&json!(10), &json!(2)));
        let shown: Vec<_> = all["turns"].as_array().unwrap().iter().filter(|t| t["role"] != "tool").collect();
        assert_eq!(some["turns"].as_array().unwrap().iter().collect::<Vec<_>>(), shown);
        // A hit points at the message that says it.
        let r = web.get("/api/recall?query=flux%20capacitor%20gigawatts");
        let h = &r["hits"][0];
        assert_eq!((&h["message_index"], &h["message_end"], &h["turn_end"], &h["kind"]), (&json!(9), &json!(9), &json!(2), &json!("assistant")));
        let i = h["message_index"].as_u64().unwrap() as usize;
        assert!(all["turns"][i]["text"].as_str().unwrap().contains("gigawatts"));
        for s in h["segments"].as_array().unwrap() {
            let m = &all["turns"][s["message_index"].as_u64().unwrap() as usize];
            assert_eq!((&m["role"], s["tool"] == true), (&s["role"], s["role"] == "tool"));
            assert!(m["text"].as_str().unwrap().contains(s["text"].as_str().unwrap().trim()));
        }
        assert_eq!(h["match"], json!({"exact": ["flux", "capacitor", "gigawatts"], "partial": [], "forms": []}));
    };
    check(&format!("/api/session/{key}/transcript"));
    check(&format!("/api/session/{key}/transcript?version={version}"));
    e.archive(std::slice::from_ref(&key), ArchiveMode::Keep, false, &no_progress).unwrap();
    assert_eq!(e.index.session(&key).unwrap().unwrap().state, State::Archived);
    check(&format!("/api/session/{key}/transcript"));

    // The same numbers (from 1) in the terminal and for an AI, also from the middle.
    let shown = w.cli(&["show", "dddddddd"]);
    assert!(shown.contains("**AI** · #10\n\nThe flux") && !shown.contains("#9\n"), "{shown}");
    assert!(w.cli(&["recall", "flux capacitor"]).contains("-10 ·"));
    let read = &w.mcp(&[("read_session", json!({"id": "dddddddd", "offset": 9}))])[0];
    assert!(read.contains("messages 10-10 of 10") && read.contains("#10\n\nThe flux") && !read.contains("tests pass"), "{read}");
    let read = &w.mcp(&[("read_session", json!({"id": "dddddddd", "limit": 3}))])[0];
    assert!(read.contains("messages 1-5 of 10") && read.contains("tests pass") && !read.contains("second"), "{read}");
}

/// The end of long messages and of long output, and what was typed while the
/// tool was at work or after a slash command.
#[test]
fn everything_said_is_found_and_shown() {
    let w = World::new(false);
    let id = "dddddddd-1111-4222-8333-555555555555";
    let words = "background noise about nothing much ".repeat(1500);
    let failed = format!("{}\nerror: quokkafault in the cart", "   Compiling step\n".repeat(200));
    let p = w.claude(id, "/w/all", &[user(format!("{words}wombatend")), tool("cargo test", failed.as_str()), ai("I see")]);
    let line = |v: Value| format!("{v}\n");
    let more = line(json!({"type": "attachment", "timestamp": "2026-12-01T01:00:00Z", "attachment": {"type": "queued_command", "commandMode": "prompt", "origin": {"kind": "human"}, "source_uuid": "q1", "prompt": "echidnaword as well"}}))
        + &line(json!({"type": "assistant", "message": {"content": [{"type": "text", "text": "Will do"}]}}))
        + &line(json!({"type": "user", "message": {"content": "<command-name>/fix</command-name>\n<command-message>fix</command-message>\n<command-args>the numbatpage</command-args>"}}));
    std::fs::write(&p, std::fs::read_to_string(&p).unwrap() + &more).unwrap();
    for q in ["wombatend", "echidnaword", "numbatpage"] {
        assert!(w.cli(&["search", q]).contains("dddddddd"), "{q}");
    }
    assert!(w.cli(&["recall", "quokkafault"]).contains("quokkafault"));
    for args in [&["show", "dddddddd"][..], &["export", "dddddddd"][..]] {
        let out = w.cli(args);
        for said in [if args[0] == "show" { " more characters]\n" } else { "wombatend\n" }, "**You** · #5\n\nechidnaword as well\n", "**You** · #7\n\n/fix the numbatpage\n"] {
            assert!(out.contains(said), "{args:?} {said}: {}", &out[out.len().saturating_sub(600)..]);
        }
    }
    let help = w.cli(&["search", "--help"]);
    assert!(help.contains("not in tool calls"), "{help}");
}

/// A session went on after its backup: its text of then isn't that of now. And
/// what a tool wrote in the person's place isn't said to be theirs.
#[test]
fn a_rebuild_keeps_what_was_said_since_the_backup() {
    let w = World::new(false);
    let id = "dddddddd-1111-4222-8333-555555555555";
    let says = [user("where do the numbats sleep"), ai("in logs"), user(format!("This session is being continued from a previous conversation about wombats\n{}and quolls", "one more line of it\n".repeat(400))), ai("right")];
    let p = w.claude(id, "/w/zoo", &says[..2]);
    let mut e = w.engine(|_| ());
    let drive = w.base().join("drive");
    std::fs::create_dir_all(&drive).unwrap();
    e.add_destination(Destination { name: "drive".into(), kind: DestinationKind::Folder { path: drive } }, Some("correct horse battery")).unwrap();
    recall::rebuild(&mut e, true, &no_progress).unwrap();
    e.backup(None, "manual", &no_progress).unwrap();
    e.sync(&no_progress).unwrap();
    assert!(e.store.local.list("memory").unwrap().len() == 1);
    drop(e);
    let old = std::fs::read_to_string(&p).unwrap();
    w.claude(id, "/w/zoo", &says);
    assert!(std::fs::read_to_string(&p).unwrap().starts_with(&old));
    for _ in 0..2 {
        let out = w.cli(&["recall", "wombats"]);
        assert!(out.contains("wombats") && !out.contains("No matching"), "{out}");
        w.cli(&["semantic", "rebuild"]);
    }
    let out = &w.mcp(&[("recall_sessions", json!({"query": "wombats"}))])[0];
    assert!(out.contains("**Automatic** · #3") && out.contains("**User** · #1"), "{out}");
    for (q, automatic) in [("wombats", true), ("quolls", true), ("numbats", false)] {
        let v: Value = serde_json::from_str(&w.cli(&["recall", q, "--json"])).unwrap();
        let of = |s: &Value| s["text"].as_str().unwrap().contains(q).then(|| s["automatic"] == true);
        assert_eq!(v["hits"][0]["segments"].as_array().unwrap().iter().find_map(of), Some(automatic), "{v}");
    }
}

/// Nothing was said in it, so there is nothing to read on.
#[test]
fn an_empty_session_can_be_asked_for() {
    let w = World::new(false);
    w.claude("dddddddd-1111-4222-8333-555555555555", "/w/zoo", &[user("<command-name>/model</command-name>")]);
    let out = w.mcp(&[("read_session", json!({"id": "dddddddd", "from": 5})), ("read_session", json!({"id": "dddddddd"}))]);
    assert_eq!(out.len(), 2);
}

#[test]
fn projects_can_be_listed_and_filtered_exactly() {
    let w = World::new(false);
    let secret = hex("project");
    let odd = format!("/w/token={secret}/app");
    for (i, p) in ["/w/shop", "/w/shop", "/w/shop-admin", odd.as_str()].iter().enumerate() {
        w.claude(&numbered(i), p, &[user(format!("checkout question {i}")), ai("the checkout works")]);
    }
    w.codex("019c0000-1111-7222-8333-444444444444", "/w/shop", &[user("checkout from another tool"), ai("same project")]);
    let web = w.web();
    web.wait_covered(5);
    let all = web.get("/api/projects");
    let mut all: Vec<(String, String, u64)> = all["projects"].as_array().unwrap().iter().map(|p| (p["project"].as_str().unwrap().into(), p["name"].as_str().unwrap().into(), p["sessions"].as_u64().unwrap())).collect();
    all.sort();
    assert_eq!(all.len(), 3);
    assert_eq!(all[0], ("/w/shop".into(), "shop".into(), 3));
    assert_eq!(all[1], ("/w/shop-admin".into(), "shop-admin".into(), 1));
    assert!(!all[2].0.contains(&secret[..8]));
    for (project, _, n) in &all {
        let s = web.get(&format!("/api/sessions?project={}", enc(project)));
        assert_eq!(s["total"], *n, "{project}");
        let r = web.get(&format!("/api/recall?query=checkout&limit=50&project={}", enc(project)));
        assert_eq!(r["searched_sessions"], *n);
        assert!(r["hits"].as_array().unwrap().iter().all(|h| h["project"] == **project) && !r["hits"].as_array().unwrap().is_empty());
    }
    assert_eq!(web.get("/api/recall?query=checkout&project=shop")["hits"], json!([]));
    drop(web);
    // On the command line part of the name is enough.
    let r: Value = serde_json::from_str(&w.cli(&["recall", "checkout", "--project", "shop", "--json"])).unwrap();
    assert_eq!(r["searched_sessions"], 4);
}

// ------------------------------------------------------------------ Ranking

const DOCKER: &str = "e0000001-1111-4222-8333-444444444444";
const COOKIE: &str = "019c0002-1111-7222-8333-444444444444";
const LOCKED: &str = "e0000003-1111-4222-8333-444444444444";
const SECRET: &str = "e0000004-1111-4222-8333-444444444444";
const MIGRATE: &str = "e0000005-1111-4222-8333-444444444444";

/// What a person's library looks like: a handful of sessions with the answers,
/// and many more full of the same common words.
fn seed_library(w: &World) {
    let log = |words: &str, n: usize| (0..n).map(|i| format!("{i:04} {words}")).collect::<Vec<_>>().join("\n");
    w.claude(
        DOCKER,
        "/w/api",
        &[
            user("Deploys take forever because the Docker image of the API is 1.8 GB. Can we make it smaller?"),
            tool("docker image ls", "REPOSITORY TAG IMAGE ID SIZE\napi latest 3f2a 1.82GB"),
            ai("Most of it is the toolchain and dev dependencies that stay in the final layer."),
            user("ok, do it"),
            tool("docker build -t api .", log("=> exporting layers", 12)),
            ai("Done. I switched the Dockerfile to a multi-stage build: compile in node:20, then copy only dist and the production dependencies into a distroless base. The container image went from 1.8 GB down to 140 MB."),
        ],
    );
    w.codex(
        COOKIE,
        "/w/portal",
        &[
            user("把后台嵌到客户网站的 iframe 里之后，登录状态总是丢失，刷新一下又要重新登录"),
            tool("rg -n cookie src", "src/session.ts:12: res.cookie('sid', id, { sameSite: 'lax' })"),
            ai("原因是浏览器在跨站 iframe 里不会带上 SameSite=Lax 的 cookie。会话 cookie 改成 SameSite=None; Secure 之后，嵌入页面里的登录状态就能保持了。"),
        ],
    );
    w.claude(
        LOCKED,
        "/w/worker",
        &[
            user("两个进程同时写的时候一直报 database is locked，数据库被锁住了，任务全部失败"),
            tool("rg -n busy_timeout", "no matches"),
            ai("根因是 SQLite 默认遇到写锁立即返回错误。现在打开连接时设置 PRAGMA busy_timeout=5000，并把写事务改成 BEGIN IMMEDIATE，锁冲突会等待而不是失败。"),
        ],
    );
    w.agy(
        SECRET,
        &[
            user("Login works locally but every request is rejected in production."),
            ai("Production has no AUTH_SECRET, so tokens are signed with a random key on every start. Set AUTH_SECRET once in the deployment environment and restart; old sessions become invalid."),
        ],
    );
    w.claude(
        MIGRATE,
        "/w/orders",
        &[
            user("The orders backfill died halfway last night. How do we avoid starting over?"),
            ai("Run the migration in batches of 500 rows and store a checkpoint after each batch, so a crash resumes from the last one instead of holding one long transaction."),
        ],
    );
    // Go tables, picture sizes, logs with every common word: many of each.
    for i in 0..6 {
        w.claude(
            &format!("f000000{i}-1111-4222-8333-444444444444"),
            "/w/gotable",
            &[
                user(format!("How do I set the column size in the Go table component, case {i}?")),
                tool("go test ./...", log("table_test.go: size of image column, container width, how wide", 40)),
                ai(format!("The table measures the size of each column first; pass a fixed size for column {i} and the container keeps its width.")),
                user("and how did the image size end up in the table?"),
                ai("Each row has an image cell; its size is read from the header, so the table shows the image size next to the name."),
            ],
        );
        w.codex(
            &format!("019c100{i}-1111-7222-8333-444444444444"),
            "/w/gallery",
            &[
                user(format!("the gallery shows WebP images at the wrong size on page {i}, how can we resize them")),
                tool("ls -la public/images", log("image container size 2048 how.webp login.webp session.webp", 60)),
                ai("Thumbnails are generated at a fixed size now; each image keeps its aspect ratio inside the container."),
                tool("cat .env.example && rg SameSite", "AUTH_SECRET=\nDB_URL=\nbusy_timeout\nSameSite\nNone\nmigration checkpoint batch"),
            ],
        );
        w.claude(
            &format!("f100000{i}-1111-4222-8333-444444444444"),
            "/w/notes",
            &[user(format!("帮我整理第 {i} 周的会议记录，数据库组和前端组分开写")), ai("已经整理好了，数据库组讨论了索引，前端组讨论了登录页面的样式和状态管理，怎么排期下周再定。")],
        );
    }
}

/// Questions in two languages, each about one session of the library. The last
/// is asked in Chinese about an English session, which only search by meaning
/// can answer.
const QUESTIONS: [(&str, &str, bool); 9] = [
    ("how did we shrink the container image size", DOCKER, true),
    ("SameSite=None", COOKIE, true),
    ("busy_timeout", LOCKED, true),
    ("AUTH_SECRET", SECRET, true),
    ("iframe 里登录状态丢失是怎么修的", COOKIE, true),
    ("数据库被锁住的问题当时怎么解决的", LOCKED, true),
    ("resume the orders migration after a crash", MIGRATE, true),
    ("smaller docker images", DOCKER, true),
    ("迁移为什么要分批次加检查点", MIGRATE, false),
];

/// Written to check the ranking, not to make it: how much meaning weighs against
/// words was set with the questions above, and these come out the same for any
/// weight from 0.4 to 0.8. The last two share no word with their session and are
/// missed; the real model finds the second of them.
const UNSEEN: [(&str, &str); 14] = [
    ("why was our docker build so big", DOCKER),
    ("multi-stage dockerfile distroless", DOCKER),
    ("image went from 1.8 GB to 140 MB", DOCKER),
    ("users get logged out inside an iframe", COOKIE),
    ("cross-site cookie not sent", COOKIE),
    ("嵌入页面 cookie 丢失", COOKIE),
    ("database is locked error with two writers", LOCKED),
    ("SQLite 写锁冲突 等待", LOCKED),
    ("production login fails but local works", SECRET),
    ("where do we set the signing secret for tokens", SECRET),
    ("backfill stopped halfway, continue where it left off", MIGRATE),
    ("批量迁移中断后如何继续", MIGRATE),
    ("镜像太大怎么减小体积", DOCKER),
    ("生产环境登录被拒绝", SECRET),
];

fn unseen_missed(e: &Engine) -> Vec<&'static str> {
    UNSEEN.iter().filter(|(q, id)| ask(e, q).hits.first().is_none_or(|h| h.session_id != *id)).map(|u| u.0).collect()
}

fn ask_all(e: &Engine, mode: RecallMode, by_meaning: bool) {
    let mut wrong = vec![];
    for (q, id, by_text) in QUESTIONS {
        if !by_text && !by_meaning {
            continue;
        }
        let r = ask(e, q);
        assert_eq!(r.mode, mode);
        if r.hits.first().map(|h| h.session_id.as_str()) != Some(id) {
            wrong.push(format!(
                "{q}: {:#?}",
                r.hits.iter().take(4).map(|h| (h.score, h.lexical_score, h.semantic_score, &h.title, h.kind, &h.matched)).collect::<Vec<_>>()
            ));
        } else {
            assert_ne!(r.hits[0].kind, Role::Tool, "{q}");
        }
    }
    assert!(wrong.is_empty(), "not first:\n{}", wrong.join("\n"));
}

#[test]
fn questions_find_their_session() {
    let w = World::new(false);
    seed_library(&w);
    let mut e = w.engine(|_| ());
    e.scan(&no_progress).unwrap();
    e.semantic_backfill(None, &no_progress).unwrap();
    ask_all(&e, RecallMode::Bm25, false);
    w.mem.set_test_embedder(true, w.base().join("models"));
    e.semantic_backfill(None, &no_progress).unwrap();
    ask_all(&e, RecallMode::Hybrid, true);
    assert_eq!(unseen_missed(&e), ["镜像太大怎么减小体积", "生产环境登录被拒绝"]);
    // Half the vectors missing changes nothing.
    e.index.conn.execute_batch("DELETE FROM memory_vectors WHERE chunk_id%2=0").unwrap();
    ask_all(&e, RecallMode::Hybrid, false);
    // The stand-in only knows a few translations. With the real model in a
    // folder, too large to come with the tests, the same is asked of that.
    if let Some(dir) = std::env::var_os("HIBERNUT_TEST_MODEL_DIR") {
        w.mem.set_test_embedder(false, PathBuf::from(dir));
        assert!(e.semantic_status().unwrap().model_ready);
        e.semantic_rebuild(&no_progress).unwrap();
        ask_all(&e, RecallMode::Hybrid, true);
        assert_eq!(unseen_missed(&e), ["镜像太大怎么减小体积"]);
    }
}

#[test]
fn a_part_of_a_word_is_not_the_word() {
    let w = World::new(false);
    w.claude(&numbered(1), "/w/a", &[user("convert the photos"), ai("Converted all of them to WebP.")]);
    w.claude(&numbered(2), "/w/b", &[user("which framework"), ai("A small web framework is enough.")]);
    w.claude(&numbered(3), "/w/c", &[user("slow requests"), ai("The timeout was too long; images are cached now.")]);
    let mut e = w.engine(|_| ());
    e.scan(&no_progress).unwrap();
    e.semantic_backfill(None, &no_progress).unwrap();
    let r = ask(&e, "web");
    let list = |v: &[String]| v.join(",");
    assert_eq!(r.hits[0].session_id, numbered(2));
    assert_eq!((list(&r.hits[0].matched.exact), list(&r.hits[0].matched.partial)), ("web".into(), "".into()));
    assert_eq!(r.hits[1].session_id, numbered(1));
    assert_eq!((list(&r.hits[1].matched.exact), list(&r.hits[1].matched.partial)), ("".into(), "web".into()));
    let m = &ask(&e, "busy_timeout image").hits[0].matched;
    assert_eq!((list(&m.exact), list(&m.partial)), ("".into(), "busy_timeout,image".into()));
}

/// The answer uses another form of the one word that tells, or writes it in one
/// piece, while others have every common word of the question.
#[test]
fn the_form_of_a_word_does_not_matter() {
    let w = World::new(false);
    let log = |words: &str| (0..180).map(|i| format!("{i:04} {words}")).collect::<Vec<_>>().join("\n");
    w.claude(
        DOCKER,
        "/w/api",
        &[
            user("Our deploys are slow. Each release pushes the whole API again. Where should I start looking?"),
            tool("docker build -t orders-api:slim .", log("=> exporting layers")),
            ai("We shrank the container image from 1.2GB to 78MB with a multi-stage Docker build; the production dependencies are all that is left."),
            user("Can you make the health check less chatty?"),
            tool("rg -n healthz src", "src/server.ts:41: app.get('/healthz', log, (_, res) => res.send('ok'))"),
            ai("Done: `/healthz` no longer goes through the request logger. Everything else is still logged."),
        ],
    );
    w.claude(
        &numbered(1),
        "/w/gotable",
        &[
            user("How do I set the column size in the Go table component, and how does the image column get its size?"),
            ai("The table measures the size of each column first; pass a fixed size and the container keeps its width. Each image cell reads its size from the header."),
        ],
    );
    w.codex(
        COOKIE,
        "/w/gallery",
        &[
            user("the gallery shows WebP images at the wrong size, how can we resize them"),
            tool("ls -la public/images", log("image container size how.webp")),
            ai("Thumbnails are generated at a fixed size now; each image keeps its aspect ratio inside the container."),
        ],
    );
    w.agy(SECRET, &[user("Login works locally but every request is rejected in production."), ai("Production has no AUTH_SECRET, so tokens are signed with a random key on every start.")]);
    w.claude(&numbered(2), "/w/shop", &[user("compress the product pictures"), tool("node scripts/resize.mjs --ratio 4:3", "ok"), ai("212 pictures went from 184MB to 61MB.")]);
    let mut e = w.engine(|_| ());
    e.scan(&no_progress).unwrap();
    e.semantic_backfill(None, &no_progress).unwrap();
    for (q, id) in [
        ("how did we shrink the container image size", DOCKER.to_string()),
        ("users couldn't log in to production", SECRET.into()),
        // Only a command has the file's name.
        ("resize.mjs", numbered(2)),
    ] {
        let r = ask(&e, q);
        assert_eq!(r.hits[0].session_id, id, "{q}: {:#?}", r.hits.iter().map(|h| (h.score, &h.title, &h.matched)).collect::<Vec<_>>());
    }
    let hit = &ask(&e, "how did we shrink the container image size").hits[0];
    assert_eq!((hit.message_index, hit.matched.partial.join(","), hit.matched.forms.join(",")), (3, "shrink".into(), "shrank".into()));
}

#[test]
fn suggestions_work_when_typed() {
    let w = World::new(false);
    let secret = hex("suggest");
    w.claude(&numbered(1), "/w/a", &[user("Fix the flaky checkout tests"), ai("They depended on the clock.")]);
    w.claude(&numbered(2), "/w/b", &[user("修复支付回调重复扣款，今天之内"), ai("加了幂等键。")]);
    w.claude(&numbered(3), "/w/c", &[user(format!("AUTH_SECRET={secret} rejected again")), ai("It had a newline in it.")]);
    w.claude(&numbered(4), "/w/d", &[user("/Users/someone/private/report.md summarize"), ai("Done.")]);
    w.claude(&numbered(5), "/w/e", &[user("write to someone@example.com about invoices"), ai("Sent.")]);
    w.claude(&numbered(6), "/w/f", &[user("ok"), ai("What next?")]);
    let web = w.web();
    web.wait_covered(6);
    let s = web.get("/api/recall/suggestions");
    let mut got: Vec<(&str, &str)> = s["suggestions"].as_array().unwrap().iter().map(|s| (s["query"].as_str().unwrap(), s["key"].as_str().unwrap())).collect();
    got.sort();
    let (k1, k2) = (format!("claude:{}", numbered(1)), format!("claude:{}", numbered(2)));
    assert_eq!(got, [("Fix the flaky checkout tests", k1.as_str()), ("修复支付回调重复扣款", k2.as_str())]);
    for (q, key) in got {
        assert_eq!(web.get(&format!("/api/recall?query={}", enc(q)))["hits"][0]["key"], key);
    }
    drop(web);
    let e = w.engine(|_| ());
    assert_eq!(e.index.list_sessions(&Filter { project: Some("/w/a".into()), ..Default::default() }).unwrap().1, 1);
}

// ------------------------------------------------------------------ For an AI

/// As `mcp.rs` counts them.
fn tokens(text: &str) -> usize {
    let each = |c: char| match c {
        c if recall::is_cjk(c) || "，。：（）「」、".contains(c) => 5,
        c if c.is_ascii_uppercase() => 2,
        c if c.is_ascii_digit() || !c.is_ascii() => 4,
        c if c.is_ascii_punctuation() => 3,
        _ => 1,
    };
    text.chars().map(each).sum::<usize>() / 4
}

/// The numbers of the messages an answer has, and what its first line says.
fn read_part(text: &str) -> (Vec<usize>, usize, usize, Option<usize>) {
    let numbers = text.lines().filter_map(|l| l.strip_prefix("**").and_then(|l| l.split_once("** · #")).map(|(_, n)| n.parse().unwrap())).collect();
    let range = text.split(" · messages ").nth(1).unwrap().split(' ').next().unwrap();
    let (from, to) = range.split_once('-').unwrap();
    let next = text.lines().find_map(|l| l.strip_prefix("next: offset=")).map(|n| n.parse().unwrap());
    (numbers, from.parse().unwrap(), to.parse().unwrap(), next)
}

#[test]
fn a_long_session_is_read_in_whole_messages() {
    let w = World::new(false);
    let id = "eeeeeeee-1111-4222-8333-444444444444";
    let mut says = vec![];
    for i in 0..60 {
        says.push(user(format!("第 {i} 个问题：{}", "数据迁移的检查点应该怎么设置".repeat(20))));
        if i % 7 == 3 {
            says.push(tool("ls", "a.txt"));
        }
        // One far longer than an answer may be.
        says.push(ai(format!("第 {i} 个回答：{}", "每个批次之后保存一次".repeat(if i == 20 { 1500 } else { 30 }))));
    }
    w.claude(id, "/w/long", &says);
    let read = |args: Value| {
        let mut a = json!({"id": "eeeeeeee"});
        a.as_object_mut().unwrap().extend(args.as_object().unwrap().clone());
        let text = w.mcp(&[("read_session", a)]).remove(0);
        assert!(tokens(&text) <= 8000, "{} tokens", tokens(&text));
        text
    };
    for tools in [false, true] {
        // Going on where it says leads through all of them, each once.
        let (mut at, mut all, mut calls) = (0, vec![], 0);
        loop {
            let text = read(json!({"offset": at, "limit": 400, "include_tools": tools}));
            let (numbers, from, to, next) = read_part(&text);
            assert_eq!(from, at + 1);
            assert!(!numbers.is_empty() && numbers.iter().all(|n| (from..=to).contains(n)), "{numbers:?} aren't {from}-{to}");
            assert!(calls == 5 || text.contains("怎么设置") || text.contains("保存一次"));
            all.extend(numbers);
            calls += 1;
            assert!(calls < 60);
            match next {
                Some(n) => assert_eq!(n, to),
                None => {
                    assert!(text.contains(&format!(" {from}-{to} of {to} ")), "{}", &text[..200]);
                    break;
                }
            }
            at = to;
        }
        assert!(calls > 3);
        assert_eq!(all.len(), 120);
        assert!(all.windows(2).all(|w| w[0] < w[1]));
    }
    // Fewer than fit: the limit decides, and it goes on after them.
    assert_eq!(read_part(&read(json!({"limit": 2}))), (vec![1, 2], 1, 2, Some(2)));

    // The long one says where it goes on, and following that gives all of it.
    let all = format!("第 20 个回答：{}", "每个批次之后保存一次".repeat(1500));
    let note = |at| read(json!({"offset": at, "limit": 1})).lines().find(|l| l.contains(" more characters in this message. To read on: ")).map(str::to_string);
    let long = (41..50).find_map(note).unwrap();
    let left = all.chars().count() - 4000;
    let (count, on) = long.trim_matches(['[', ']']).split_once(" more characters in this message. To read on: ").unwrap();
    let at = |on: &str| -> (usize, usize) {
        let (offset, from) = on.strip_prefix("offset=").unwrap().split_once(", from=").unwrap();
        (offset.parse().unwrap(), from.parse().unwrap())
    };
    let (offset, mut from) = at(on);
    assert_eq!((count.parse::<usize>().unwrap(), from), (left, 4000));
    let mut got: String = all.chars().take(4000).collect();
    let mut parts = 0;
    loop {
        let text = read(json!({"offset": offset, "from": from, "limit": 1}));
        let part = text.split("**AI** · #").nth(1).unwrap().split("\n\n").nth(1).unwrap();
        got.push_str(part.trim_matches('…'));
        parts += 1;
        assert!(parts < 9);
        match text.lines().find_map(|l| l.strip_prefix("next: ").filter(|n| n.contains("from"))).map(at) {
            Some((o, f)) => {
                assert!(o == offset && f > from + 4000, "as much as there is room for");
                from = f;
            }
            None => break,
        }
    }
    assert!(got == all && parts > 1);
    assert!(read(json!({"offset": offset, "from": 99_999})).contains(&format!("it has {} characters", all.chars().count())));
    // Past its end come the messages after it.
    assert!(read(json!({"offset": offset, "from": all.chars().count() - 5})).contains("第 21 个问题"));

    // The end, without knowing how long it is.
    let end = read(json!({"last": 3}));
    let (numbers, from, to, next) = read_part(&end);
    assert_eq!((numbers.len(), numbers[0], next), (3, from, None));
    assert!(end.contains(&format!("-{to} of {to} ")) && end.contains("第 59 个回答") && end.contains("第 58 个回答") && !end.contains("第 58 个问题"));
    // More than fits: the very end stays, and it says where the rest begins.
    let end = read(json!({"last": 50}));
    let (numbers, from, to, _) = read_part(&end);
    assert!(numbers.len() > 5 && numbers.len() < 50 && numbers[0] == from && *numbers.last().unwrap() == to && end.contains("第 59 个回答"));
    let at: usize = end.lines().find_map(|l| l.split_once("Earlier ones: offset=")).unwrap().1.parse().unwrap();
    let (numbers, ..) = read_part(&read(json!({"offset": at, "limit": 1})));
    assert_eq!(numbers, [at + 1]);
    assert!(at + 1 < from);
}

#[test]
fn what_an_ai_recalls_stays_short_and_says_everything_once() {
    let w = World::new(false);
    // Every message matches. Its mark comes last, as the title shows the start.
    let says = |s: usize, n: usize| -> Vec<Say> { (0..n).map(|i| if i % 2 == 0 { user(format!("{} 标记{s}-{i}结束", "订单回填的检查点间隔".repeat(90))) } else { ai(format!("{} 标记{s}-{i}结束", "检查点间隔取两千行".repeat(100))) }).collect() };
    w.claude(&numbered(1), "/w/orders", &says(1, 80));
    let ask = |args: Value| w.mcp(&[("recall_sessions", args)]).remove(0);
    let marks = |text: &str| {
        let all: Vec<String> = text.split("标记").skip(1).map(|t| t.split("结束").next().unwrap().to_string()).filter(|m| m.contains('-')).collect();
        let different: std::collections::HashSet<_> = all.iter().cloned().collect();
        assert_eq!(all.len(), different.len(), "twice: {all:?}");
        all.len()
    };
    let blocks = |text: &str, kind: &str| text.matches(kind).count();
    let text = ask(json!({"query": "检查点间隔", "limit": 30, "neighbors": 3}));
    assert!(tokens(&text) <= 8000 && tokens(&text) > 5000, "{}", tokens(&text));
    let hits = blocks(&text, "[verbatim passage");
    assert!(hits >= 3 && marks(&text) >= hits);
    assert!(text.contains(&format!("Found {hits} matching passages")));
    let left = text.split("Left out to keep this short: ").nth(1).expect("says so").split(' ').next().unwrap();
    assert_eq!(left.parse::<usize>().unwrap() + hits, 30);

    // Room for all: what is around a match is there, but not a second time.
    for s in 2..5 {
        let said = |i: usize| format!("{}{} 标记{s}-{i}结束", "背景说明".repeat(90), if i == 3 { " zookeeper" } else { "" });
        // Three passages, the match in the middle one.
        w.claude(&numbered(s), "/w/small", &[user(said(0)), ai(said(1)), user(said(2)), ai(said(3)), user(said(4))]);
    }
    let text = ask(json!({"query": "zookeeper", "project": "small", "neighbors": 3}));
    assert_eq!((blocks(&text, "[verbatim passage"), blocks(&text, "[context before"), blocks(&text, "[context after"), marks(&text)), (3, 3, 3, 15), "{text}");
    assert!(!text.contains("Left out"));
    // In the order they were said.
    assert!(text.find("[context before") < text.find("[verbatim passage") && text.find("[verbatim passage") < text.find("[context after"));
}

/// Looking something up is written down in the session that asked. That must
/// not become the best match for the same question next time.
#[test]
fn asking_hibernut_leaves_no_trace_in_recall() {
    let w = World::new(false);
    let answer = numbered(1);
    w.claude(&answer, "/w/orders", &[user("How large should each step be?"), ai("The orders backfill saves a checkpoint after 2000 rows.")]);
    let question = "orders backfill checkpoint batch size";
    let found = format!("Found 1 matching passages, verbatim: {question}. The orders backfill saves a checkpoint.");
    // Of each tool, one that asked over MCP or in a shell.
    for i in 10..13 {
        let id = numbered(i);
        let (name, input) = if i % 2 == 0 { ("mcp__hibernut__recall_sessions", json!({"query": question})) } else { ("Bash", json!({"command": format!("hibernut recall '{question}'")})) };
        let lines = [
            json!({"type": "user", "cwd": "/w/asks", "sessionId": id, "message": {"role": "user", "content": "please look that up with hibernut"}}),
            json!({"type": "assistant", "message": {"content": [{"type": "tool_use", "id": "t1", "name": name, "input": input}]}}),
            json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "t1", "content": found}]}}),
            json!({"type": "assistant", "message": {"content": [{"type": "text", "text": "Found it."}]}}),
        ];
        write(&w.base().join(format!("claude/-w-asks/{id}.jsonl")), &lines.map(|l| format!("{l}\n")).concat());
    }
    let id = numbered(20);
    let item = |p: Value| json!({"timestamp": "2026-12-05T09:00:01Z", "type": "response_item", "payload": p});
    let lines = [
        json!({"timestamp": "2026-12-05T09:00:00Z", "type": "session_meta", "payload": {"id": id, "cwd": "/w/asks"}}),
        item(json!({"type": "message", "role": "user", "content": [{"type": "input_text", "text": "please look that up"}]})),
        item(json!({"type": "function_call", "call_id": "c1", "name": "mcp__hibernut__recall_sessions", "arguments": json!({"query": question}).to_string()})),
        item(json!({"type": "function_call_output", "call_id": "c1", "output": found})),
    ];
    write(&w.base().join(format!("codex/sessions/2026/12/05/rollout-2026-12-05T09-00-00-{id}.jsonl")), &lines.map(|l| format!("{l}\n")).concat());
    let agy = numbered(30);
    let lines = [
        json!({"source": "USER_EXPLICIT", "type": "USER_INPUT", "content": "please look that up"}),
        json!({"source": "MODEL", "type": "PLANNER_RESPONSE", "content": "", "tool_calls": [{"name": "call_mcp_tool", "args": {"ServerName": "\"hibernut\"", "ToolName": "\"recall_sessions\""}}]}),
        json!({"source": "MODEL", "type": "MCP_TOOL", "content": found}),
    ];
    write(&w.base().join(format!("agy-ide/brain/{agy}/.system_generated/logs/transcript_full.jsonl")), &lines.map(|l| format!("{l}\n")).concat());
    // Someone who only talks about it is found.
    let talk = numbered(40);
    w.claude(&talk, "/w/talk", &[user("does hibernut recall know the zanzibar rollout?"), ai("Yes: hibernut search zanzibar finds it."), tool("grep -rn 'hibernut recall' docs", "docs/zanzibar.md: hibernut recall")]);

    let mut e = w.engine(|_| ());
    e.scan(&no_progress).unwrap();
    e.semantic_backfill(None, &no_progress).unwrap();
    let r = ask(&e, question);
    assert!(r.coverage.complete && r.coverage.unreadable_sessions == 0, "{:?}", r.coverage);
    assert_eq!(r.hits.iter().map(|h| h.session_id.as_str()).collect::<Vec<_>>(), [answer.as_str()]);
    let n: i64 = e.index.conn.query_row("SELECT COUNT(*) FROM memory_chunks WHERE body LIKE '%backfill%'", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 1);
    let r = ask(&e, "zanzibar");
    assert_eq!(r.hits[0].session_id, talk);
    assert_eq!(r.hits[0].segments.len(), 4, "its own calls stay: {:?}", r.hits[0].segments);
    // Reading the conversation still shows all of it.
    for id in [&numbered(10), &numbered(11), &id, &agy] {
        let shown = w.cli(&["show", id, "--tools"]);
        assert!(shown.contains("Found 1 matching passages"), "{shown}");
    }
}

/// Found and reported only if there is nothing else to look for: `match` is
/// what the page goes by when it says that nothing has the words.
#[test]
fn very_common_words_count_when_they_are_all_there_is() {
    let w = World::new(false);
    for (i, text) in ["我想知道为什么会这样", "请求超时了，重试三次", "The parser is done."].into_iter().enumerate() {
        w.claude(&numbered(i), "/w/common", &[user(text), ai("ok")]);
    }
    let mut e = w.engine(|_| ());
    e.scan(&no_progress).unwrap();
    e.semantic_backfill(None, &no_progress).unwrap();
    let matched = |q: &str, i: usize| ask(&e, q).hits.into_iter().find(|h| h.session_id == numbered(i)).map(|h| h.matched.exact);
    assert_eq!(matched("为什么", 0), Some(vec!["为什么".to_string()]));
    assert_eq!(matched("为什么会超时", 1), Some(vec!["超时".to_string()]));
    assert!(matched("为什么会超时", 0).is_none_or(|m| m.is_empty()), "only the filler is there");
}

/// `C++`, `C#` and the like aren't the letter, in words and in Chinese.
#[test]
fn names_with_signs_are_found() {
    let w = World::new(false);
    for (i, text) in ["The parser is written in C++17 for speed.", "我们用C#写了后端", "Port the service to .NET 8 first.", "F# was too exotic.", "See section C for the net profit."].into_iter().enumerate() {
        w.claude(&numbered(i), "/w/langs", &[user("which language, and why"), ai(text)]);
    }
    let mut e = w.engine(|_| ());
    e.scan(&no_progress).unwrap();
    e.semantic_backfill(None, &no_progress).unwrap();
    for (q, i) in [("C++", 0), ("c++ parser", 0), ("C#", 1), ("C# 后端", 1), (".NET", 2), ("F#", 3)] {
        let r = ask(&e, q);
        assert_eq!(r.hits.first().map(|h| h.session_id.clone()), Some(numbered(i)), "{q}");
        let want = q.split(' ').next().unwrap();
        assert!(r.hits[0].matched.exact.iter().any(|m| m == want), "{q}: {:?}", r.hits[0].matched);
        let (rows, _) = e.index.list_sessions(&Filter { query: Some(q.into()), ..Default::default() }).unwrap();
        assert_eq!(rows.iter().map(|r| r.session_id.clone()).collect::<Vec<_>>(), [numbered(i)], "{q}");
    }
    for q in ["\"", "a AND (", "NEAR(", "^x*", "c+++", "#", "++", "\"unclosed c++"] {
        ask(&e, q);
    }
    // The same words for an AI and in the terminal.
    let r = w.mcp(&[("search_sessions", json!({"query": "speed parser C++"})), ("search_sessions", json!({"query": "\"speed parser\""}))]);
    assert!(r[0].contains(&numbered(0)) && r[0].contains("match:") && r[1].contains("No matching"), "{r:?}");
    assert!(w.cli(&["search", "speed", "parser"]).contains("Found 1 session"));
}
