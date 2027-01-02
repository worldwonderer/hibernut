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

    /// Status, head and body of an answer that may be anything.
    fn raw(&self, path: &str, token: &str) -> (u16, String, Vec<u8>) {
        let req = format!("GET {path} HTTP/1.0\r\nHost: 127.0.0.1:{}\r\nx-hibernut-token: {token}\r\n\r\n", self.port);
        for _ in 0..5 {
            let mut resp = vec![];
            let sent = std::net::TcpStream::connect(("127.0.0.1", self.port)).and_then(|mut s| {
                s.write_all(req.as_bytes())?;
                s.read_to_end(&mut resp)
            });
            if let (Ok(_), Some(at)) = (sent, resp.windows(4).position(|w| w == b"\r\n\r\n")) {
                let head = String::from_utf8(resp[..at].to_vec()).unwrap().to_lowercase();
                return (head[9..12].parse().unwrap(), head, resp[at + 4..].to_vec());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("no answer for {path}");
    }

    fn picture(&self, id: &str, message: usize, n: usize) -> (u16, String, Vec<u8>) {
        self.raw(&format!("/api/session/claude:{id}/picture/{message}/{n}"), &self.token)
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

/// The page links a Codex fork to the conversation it goes on from.
#[test]
fn a_fork_leads_to_what_came_before() {
    let (old, fork) = ("019a0000-0000-7000-8000-000000000001", "019a0000-0000-7000-8000-000000000002");
    let web = Web::start(2, |d| {
        for (id, base, says) in [(old, Value::Null, "Where it began"), (fork, json!({"thread_id": old, "end_ordinal_exclusive": 1}), "Where it went")] {
            let lines = [
                json!({"timestamp":"2026-12-01T10:00:00Z","type":"session_meta","payload":{"id":id,"cwd":"/w/shop","history_base":base,"forked_from_id":base["thread_id"]}}),
                json!({"timestamp":"2026-12-01T10:00:01Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":says}]}}),
            ];
            let dir = d.parent().unwrap().join("codex/sessions/2026/12/01");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(format!("rollout-2026-12-01T10-00-00-{id}.jsonl")), lines.map(|l| format!("{l}\n")).concat()).unwrap();
        }
    });
    let from = |id: &str| web.get(&format!("/api/session/codex:{id}/transcript"))["continues_from"].clone();
    assert_eq!(from(fork), json!({"key": format!("codex:{old}"), "title": "Where it began"}));
    assert!(from(old).is_null());
}

/// Find in a conversation goes through all of it: what the page doesn't hold,
/// and what is hidden, which is told apart.
#[test]
fn find_in_a_conversation_covers_all_of_it() {
    let filler = "One more line of the plan, nothing special in it.\n".repeat(300);
    let secret = "sk-ant-api03-SUPERSECRETKEY9876543210";
    let web = Web::start(1, |d| {
        session(
            d,
            LONG,
            "/w/shop",
            &[
                ("user", "Plan the Zebrawood cabinet, ZEBRAWOOD only"),
                ("assistant", &filler),
                ("assistant", &filler),
                ("assistant", &format!("Then `zebrawood` **hinge**. {secret}")),
                ("user", &"way too long ".repeat(3000)),
                ("assistant", "A call stack, then a call for another stack. 调用 链，然后是链。"),
            ],
        );
        let file = d.join(hibernut::agents::claude::project_dir_name("/w/shop")).join(format!("{LONG}.jsonl"));
        let mut f = std::fs::OpenOptions::new().append(true).open(file).unwrap();
        let call = json!({"type": "assistant", "message": {"content": [{"type": "tool_use", "name": "Bash", "input": {"command": "grep zebrawood plan.md"}}]}});
        writeln!(f, "{call}").unwrap();
    });
    let find = |q: &str| web.get(&format!("/api/session/claude:{LONG}/find?q={q}"));
    let r = find("zebraWOOD");
    let at = |m: &Value| m["at"].as_array().unwrap().len();
    let m = r["matches"].as_array().unwrap();
    assert_eq!(m.iter().map(|m| (m["index"].as_u64().unwrap(), at(m))).collect::<Vec<_>>(), [(0, 2), (1, 1)]);
    assert_eq!((&r["total"], &r["hidden"], &r["cut"]), (&json!(3), &json!(1), &json!(0)));
    // A long message to its end.
    assert_eq!(find("way%20too%20long")["total"], 3000);
    // Markdown isn't in the way.
    assert_eq!(find("then%20zebrawood%20hinge")["total"], 1);
    let r = find("zebrawood&tools=true");
    assert_eq!((&r["total"], &r["hidden"]), (&json!(4), &json!(0)));
    // All of what is typed counts, also if it starts like the line of a tool.
    assert_eq!(["call%20stack", "call%20", "stack", "%E8%B0%83%E7%94%A8%20%E9%93%BE", "%E9%93%BE"].map(|q| find(q)["total"].as_u64().unwrap()), [1, 2, 2, 1, 2]);
    // A masked secret can't be guessed at letter by letter.
    assert_eq!((&find("SUPERSECRET")["total"], &find("SUPERSECRET")["hidden"]), (&json!(0), &json!(0)));
    assert_eq!(find("%20")["total"], 0);
}

/// A tiny PNG, and what isn't a picture although it says so.
const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
const SVG: &str = "PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciPjxzY3JpcHQ+PC9zY3JpcHQ+PC9zdmc+";

fn session_with_pictures(dir: &Path, id: &str, project: &str) {
    let picture = |mime: &str, data: &str| json!({"type": "image", "source": {"type": "base64", "media_type": mime, "data": data}});
    let line = json!({"type": "user", "cwd": project, "sessionId": id, "timestamp": "2026-12-01T10:00:00Z", "message": {"role": "user", "content": [
        {"type": "text", "text": "The button is cut off"}, picture("text/html", PNG), picture("image/png", SVG), picture("image/png", &PNG.repeat(160_000).replace('=', "A"))
    ]}});
    let dir = dir.join(hibernut::agents::claude::project_dir_name(project));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(format!("{id}.jsonl"));
    std::fs::write(&file, format!("{line}\n")).unwrap();
    // Long unused, so it can be archived.
    let f = std::fs::File::options().write(true).open(file).unwrap();
    f.set_modified(std::time::SystemTime::now() - Duration::from_secs(60 * 86_400)).unwrap();
}

/// Pictures are for the page alone, are what their bytes say, and come from
/// the archive just as well; if that is away, the page is told so.
#[test]
fn pictures_of_active_and_archived_sessions() {
    let web = Web::start(1, |d| session_with_pictures(d, LONG, "/w/shop"));
    let t = web.get(&format!("/api/session/claude:{LONG}/transcript"));
    assert_eq!(t["turns"][0]["pictures"], 3);
    let check = || {
        let (status, head, body) = web.picture(LONG, 0, 0);
        assert_eq!(status, 200);
        assert!(head.contains("content-type: image/png") && head.contains("x-content-type-options: nosniff") && head.contains("default-src 'none'"), "{head}");
        assert!(body.starts_with(b"\x89PNG") && body.len() == 70, "{}", body.len());
        for (n, status, code) in [(1, 415, "unsupported"), (2, 413, "too_large"), (3, 404, "not_found")] {
            let (s, _, body) = web.picture(LONG, 0, n);
            let v: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!((s, v["code"].as_str()), (status, Some(code)));
        }
    };
    check();
    assert_eq!(web.raw(&format!("/api/session/claude:{LONG}/picture/0/0"), "wrong").0, 401);

    // Everywhere else there is only a word for them.
    for args in [&["export", LONG][..], &["export", LONG, "--brief"], &["export", LONG, "--tools", "--no-mask"]] {
        let out = web.cmd(args).output().unwrap();
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(out.status.success() && text.contains("[image]") && !text.contains(&PNG[..40]), "{text}");
    }

    assert!(web.cmd(&["settings", "ai", "true"]).output().unwrap().status.success());
    let mut mcp = web.cmd(&["mcp"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    let ask = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "read_session", "arguments": {"id": LONG}}});
    writeln!(mcp.stdin.take().unwrap(), "{ask}").unwrap();
    let out = String::from_utf8(mcp.wait_with_output().unwrap().stdout).unwrap();
    assert!(out.contains("The button is cut off") && !out.contains(&PNG[..40]), "{out}");

    let drive = web.tmp.path().join("drive");
    std::fs::create_dir_all(&drive).unwrap();
    let run = |args: &[&str]| {
        let o = web.cmd(args).env("HIBERNUT_PASSPHRASE", "correct horse battery").output().unwrap();
        assert!(o.status.success(), "{args:?}: {}", String::from_utf8_lossy(&o.stderr));
    };
    run(&["dest", "add", "folder", drive.to_str().unwrap()]);
    run(&["key", "export", web.tmp.path().join("recovery.txt").to_str().unwrap()]);
    run(&["archive", LONG, "--move", "--yes"]);
    // While it is away nothing can be read, so first without any copy in memory.
    std::fs::rename(&drive, web.tmp.path().join("unplugged")).unwrap();
    let (status, _, body) = web.picture(LONG, 0, 0);
    let v: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!((status, v["code"].as_str()), (400, Some("destination_unreachable")), "{v}");
    std::fs::rename(web.tmp.path().join("unplugged"), &drive).unwrap();
    check();
    // The next one, and every search, doesn't get it all from there again. A
    // sync lets go of it.
    std::fs::rename(&drive, web.tmp.path().join("unplugged")).unwrap();
    check();
    assert_eq!(web.get(&format!("/api/session/claude:{LONG}/find?q=button"))["total"], 1);
    let packs = web.tmp.path().join("home/data/store/packs");
    let here = || walkdir::WalkDir::new(&packs).into_iter().flatten().filter(|f| f.file_type().is_file()).count();
    assert!(here() > 0);
    std::fs::rename(web.tmp.path().join("unplugged"), &drive).unwrap();
    run(&["sync"]);
    assert_eq!(here(), 0);
    // A sync can't while another location is away, so nothing is kept here.
    let usb = web.tmp.path().join("usb");
    std::fs::create_dir_all(&usb).unwrap();
    run(&["dest", "add", "folder", usb.to_str().unwrap()]);
    std::fs::rename(&usb, web.tmp.path().join("drawer")).unwrap();
    check();
    assert_eq!(web.get(&format!("/api/session/claude:{LONG}/find?q=button"))["total"], 1);
    assert_eq!(here(), 0);
}

/// `Copy for another tool` and `export --brief` give the same text, masked,
/// and name the session only while an AI may read it.
#[test]
fn a_brief_to_paste_into_another_tool() {
    let secret = "sk-ant-api03-SUPERSECRETKEY9876543210";
    let web = Web::start(1, |d| session(d, LONG, "/w/shop", &[("user", &format!("Use {secret} for the shop")), ("assistant", "It works now.")]));
    let r = web.get(&format!("/api/session/claude:{LONG}/brief"));
    assert_eq!((&r["included"], &r["total"], &r["shortened"]), (&json!(2), &json!(2), &json!(0)));
    let text = r["text"].as_str().unwrap();
    assert!(text.contains("It works now.") && text.contains("/w/shop") && !text.contains("SUPERSECRET"), "{text}");
    let export = || String::from_utf8(web.cmd(&["export", LONG, "--brief"]).output().unwrap().stdout).unwrap();
    assert_eq!(export(), text);
    assert!(web.cmd(&["settings", "ai", "true"]).output().unwrap().status.success());
    assert!(export().contains(&format!("read_session tool, id: {LONG}")));
    assert!(web.cmd(&["settings", "ai", "false"]).output().unwrap().status.success());
    assert!(!export().contains("read_session"));
    assert!(!web.cmd(&["export", LONG, "--brief", "--no-mask"]).output().unwrap().status.success());
}

/// "Last 30 days" on the Find page: the messages' time when searching, the
/// session's last change in the list.
#[test]
fn find_can_be_limited_to_the_last_days() {
    let web = Web::start(2, |d| {
        session(d, LONG, "/w/shop", &[("user", "Where is the marmalade?")]);
        session(d, SHORT, "/w/api", &[("user", "More marmalade please")]);
        let old = d.join(hibernut::agents::claude::project_dir_name("/w/shop")).join(format!("{LONG}.jsonl"));
        let text = std::fs::read_to_string(&old).unwrap().replace("2026-12-01T", "2020-12-01T");
        std::fs::write(&old, text).unwrap();
        std::fs::File::options().write(true).open(&old).unwrap().set_modified(std::time::SystemTime::now() - Duration::from_secs(60 * 86_400)).unwrap();
        // Written with the time of this test run.
        let new = d.join(hibernut::agents::claude::project_dir_name("/w/api")).join(format!("{SHORT}.jsonl"));
        let now = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
        let text = std::fs::read_to_string(&new).unwrap().replace("2026-12-01T10:00:00Z", &now);
        std::fs::write(&new, text).unwrap();
    });
    let list = |q: &str| web.get(&format!("/api/sessions?{q}"))["total"].clone();
    assert_eq!((list("since_days=30"), list("since_days=90"), list("")), (json!(1), json!(2), json!(2)));
    let recall = |q: &str| web.get(&format!("/api/memory/recall?query=marmalade{q}"))["total"].clone();
    assert_eq!((recall("&since_days=30"), recall("")), (json!(1), json!(2)));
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

/// Edit > Find in the Mac app calls the page by name.
#[test]
fn the_desktop_menu_finds_its_functions() {
    let desktop = include_str!("../../hibernut-desktop/src/main.rs");
    let names: Vec<&str> = desktop.split("evaluate_script(\"").skip(1).map(|x| x.split("();").next().unwrap()).collect();
    assert_eq!(names, ["findCommand", "settingsCommand"]);
    for name in names {
        assert!(include_str!("../ui/app.js").contains(&format!("\nfunction {name}() {{")), "{name}");
    }
}

/// Eight sizes of text, and lines as thin as the screen can show them.
#[test]
fn text_sizes_and_hairlines_come_from_one_place() {
    let css = include_str!("../ui/app.css");
    for l in css.lines() {
        for x in l.split("font").skip(1).filter(|x| x.starts_with(':') || x.starts_with("-size:")) {
            let v = x.split([';', '}']).next().unwrap();
            let Some(px) = v.split("px").next().filter(|_| v.contains("px")) else { continue };
            let size = px.rsplit([' ', ':']).next().unwrap();
            // 16 is for fingers only: iOS zooms into a field with less.
            assert!(["11", "12", "13", "14", "15", "16", "17", "20", "24"].contains(&size), "{l}");
        }
        assert!(!l.contains("0.5px") || l.contains("--hair: 0.5px"), "{l}");
    }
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
