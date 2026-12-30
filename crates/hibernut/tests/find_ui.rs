//! What the Find page, the transcript drawer and the MCP section of the
//! settings ask the web server for.

use hibernut::config::{Config, Paths};
use hibernut::engine::Engine;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_hibernut");

struct Web {
    tmp: tempfile::TempDir,
    child: Option<Child>,
    port: u16,
    token: String,
}

impl Drop for Web {
    fn drop(&mut self) {
        if let Some(c) = &mut self.child {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

impl Web {
    /// A server for the Claude sessions `seed` writes, all of them indexed.
    fn start(sessions: u64, seed: impl FnOnce(&Path)) -> Web {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        std::fs::create_dir_all(base.join("models")).unwrap();
        seed(&base.join("claude"));
        let home = base.join("home");
        let paths = Paths { config_file: home.join("config.toml"), data_dir: home.join("data") };
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let mut cfg = Config::load_or_init(&paths).unwrap();
        cfg.web.port = port;
        cfg.check_updates = false;
        cfg.agents.claude_dir = Some(base.join("claude"));
        cfg.agents.codex_dir = Some(base.join("codex"));
        cfg.agents.agy_cli_dir = Some(base.join("agy-cli"));
        cfg.agents.agy_ide_dir = Some(base.join("agy-ide"));
        cfg.save(&paths).unwrap();
        drop(Engine::open_at(paths.clone()).unwrap());
        let token = hibernut::web::load_token(&paths).unwrap();
        let mut web = Web { tmp, child: None, port, token };
        let child = web.cmd(&["web", "--no-open"]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        web.child = Some(child);
        let t0 = Instant::now();
        loop {
            if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
                let o = web.get("/api/overview?scan=0");
                if o["coverage"]["discovered_sessions"] == sessions && o["coverage"]["complete"] == true && o["scanning"]["running"] == false {
                    return web;
                }
            }
            assert!(t0.elapsed() < Duration::from_secs(60), "the library isn't ready");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// The program itself, unable to see anything outside this folder.
    fn cmd(&self, args: &[&str]) -> Command {
        let base = self.tmp.path();
        let mut c = Command::new(BIN);
        c.args(args)
            .env("HIBERNUT_HOME", base.join("home"))
            .env("HIBERNUT_CLAUDE_DIR", base.join("claude"))
            .env("HIBERNUT_CODEX_DIR", base.join("codex"))
            .env("HIBERNUT_AGY_CLI_DIR", base.join("agy-cli"))
            .env("HIBERNUT_AGY_IDE_DIR", base.join("agy-ide"))
            .env("HIBERNUT_MODEL_DIR", base.join("models"))
            .env("HIBERNUT_MEMORY_TEST_EMBEDDER", "0")
            .env("HIBERNUT_LANG", "en");
        c
    }

    fn call(&self, method: &str, path: &str, body: &str) -> Value {
        let port = self.port;
        let req = format!(
            "{method} {path} HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\nx-hibernut-token: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            self.token,
            body.len()
        );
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
                return serde_json::from_str(body).unwrap();
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("no answer for {path}");
    }

    fn get(&self, path: &str) -> Value {
        self.call("GET", path, "")
    }
}

fn session(dir: &Path, id: &str, project: &str, says: &[(&str, &str)]) {
    let lines: String = says
        .iter()
        .enumerate()
        .map(|(i, (role, text))| {
            let mut message = json!({"role": role, "content": [{"type": "text", "text": text}]});
            if *role == "assistant" {
                message["model"] = json!("claude-opus-5-5");
            }
            format!("{}\n", json!({"type": role, "cwd": project, "sessionId": id, "timestamp": format!("2026-12-01T10:{i:02}:00Z"), "message": message}))
        })
        .collect();
    let dir = dir.join(hibernut::agents::claude::project_dir_name(project));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(format!("{id}.jsonl")), lines).unwrap();
}

const LONG: &str = "aaaaaaaa-1111-4222-8333-000000000001";
const SHORT: &str = "bbbbbbbb-1111-4222-8333-000000000002";

/// What an AI says in a row counts as one message, so a hit can be further into
/// it than the conversation shows: the page then asks for that message alone.
#[test]
fn a_long_message_can_be_had_in_full() {
    let filler = "One more line of the plan, nothing special in it.\n".repeat(300);
    let secret = "sk-ant-api03-SUPERSECRETKEY9876543210";
    let end = format!("The zebrawood hinge goes on the left. {secret}");
    let web = Web::start(1, |d| session(d, LONG, "/w/shop", &[("user", "Plan the cabinet"), ("assistant", &filler), ("assistant", &filler), ("assistant", &end), ("user", "Thanks")]));
    let hit = web.get("/api/memory/recall?query=zebrawood%20hinge")["hits"][0].clone();
    assert_eq!(hit["message_index"], 1);
    let t = web.get(&format!("/api/session/claude:{LONG}/transcript"));
    let shown = &t["turns"][1];
    assert_eq!(shown["clipped"], true);
    assert!(!shown["text"].as_str().unwrap().contains("zebrawood"));
    assert_eq!(t["turns"][0]["clipped"], false);

    let one = web.get(&format!("/api/session/claude:{LONG}/transcript?message=1"));
    let turns = one["turns"].as_array().unwrap();
    assert_eq!(turns.len(), 1, "only the one asked for");
    assert_eq!((&turns[0]["index"], &turns[0]["clipped"]), (&json!(1), &json!(false)));
    let text = turns[0]["text"].as_str().unwrap();
    assert!(text.contains("zebrawood") && !text.contains(secret), "in full, still masked");
    assert_eq!((&one["messages_total"], &one["turns_total"]), (&json!(3), &json!(2)));
}

/// The computer chosen on the Find page counts for searching too.
#[test]
fn recall_can_be_limited_to_one_computer() {
    let web = Web::start(2, |d| {
        session(d, LONG, "/w/shop", &[("user", "Where is the marmalade?"), ("assistant", "On the shelf.")]);
        session(d, SHORT, "/w/api", &[("user", "More marmalade please"), ("assistant", "Done.")]);
    });
    let me = web.get("/api/overview?scan=0")["device_id"].as_str().unwrap().to_string();
    let here = web.get(&format!("/api/memory/recall?query=marmalade&device={me}"));
    assert_eq!((here["total"].as_u64(), here["searched_sessions"].as_u64()), (Some(2), Some(2)));
    let other = web.get("/api/memory/recall?query=marmalade&device=another");
    assert_eq!((other["total"].as_u64(), other["searched_sessions"].as_u64()), (Some(0), Some(0)));
    let posted = web.call("POST", "/api/memory/recall?device=another", r#"{"query":"marmalade"}"#);
    assert_eq!(posted["total"], 0);
}

/// Taking off the pause is enough: new sessions don't have to wait for the
/// next scan to be read.
#[test]
fn indexing_goes_on_when_the_pause_ends() {
    let web = Web::start(1, |d| session(d, LONG, "/w/shop", &[("user", "Hello"), ("assistant", "Hi.")]));
    web.call("POST", "/api/memory/pause", r#"{"paused":true}"#);
    session(&web.tmp.path().join("claude"), SHORT, "/w/api", &[("user", "Late rhubarb"), ("assistant", "Noted.")]);
    assert!(web.cmd(&["sessions", "--json"]).output().unwrap().status.success());
    let st = web.get("/api/memory/status");
    assert_eq!((&st["paused"], &st["coverage"]["pending_sessions"]), (&json!(true), &json!(1)));
    web.call("POST", "/api/memory/pause", r#"{"paused":false}"#);
    let t0 = Instant::now();
    while web.get("/api/memory/status")["coverage"]["complete"] != true {
        assert!(t0.elapsed() < Duration::from_secs(30), "still not read");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The snippet to paste names this very program, and only two tools need the
/// user's approval.
#[test]
fn settings_say_how_to_connect_an_ai_tool() {
    let web = Web::start(0, |_| {});
    let i = web.get("/api/mcp/info");
    let snippet: Value = serde_json::from_str(i["antigravity"]["json"].as_str().unwrap()).unwrap();
    let server = &snippet["mcpServers"]["hibernut"];
    let command = Path::new(server["command"].as_str().unwrap());
    assert!(command.is_absolute() && command.exists(), "{command:?}");
    assert_eq!(server["args"], json!(["mcp"]));
    let file = Path::new(i["antigravity"]["file"].as_str().unwrap());
    assert!(file.is_absolute() && file.ends_with(Path::new(".gemini").join("config").join("mcp_config.json")), "{file:?}");
    let asks: Vec<&str> = i["tools"].as_array().unwrap().iter().filter(|t| t["asks_first"] == true).map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(asks, ["restore_session", "archive_sessions"]);
    assert_eq!(i["tools"].as_array().unwrap().len(), 7);
}

/// The desktop app runs on macOS 11, whose WebKit fails on look-behind: one
/// such pattern and no search shows a result there.
#[test]
fn the_page_has_no_patterns_old_webkit_cannot_read() {
    let js = include_str!("../ui/app.js");
    assert!(!js.contains("(?<!") && !js.contains("(?<="));
}

/// In a plain script the second function of a name silently replaces the first.
#[test]
fn the_page_defines_every_function_once() {
    let js = include_str!("../ui/app.js");
    let mut seen = std::collections::HashSet::new();
    for l in js.lines() {
        if let Some(f) = l.strip_prefix("async ").unwrap_or(l).strip_prefix("function ") {
            let name = f.split('(').next().unwrap();
            assert!(seen.insert(name), "{name} is defined twice");
        }
    }
    assert!(seen.len() > 100);
}
