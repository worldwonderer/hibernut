//! The usage page, the overview, `hibernut usage` and `hibernut status` count
//! the same requests over the same local days and say the same about their cost.

use chrono::{Local, NaiveDate, TimeZone};
use hibernut::config::{Config, Paths};
use hibernut::util::now_ms;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

const DAY: i64 = 86_400_000;

/// A hibernut of its own: home, agents' folders and (optionally) time zone.
struct Home {
    dir: tempfile::TempDir,
    tz: Option<String>,
    port: u16,
}

struct Web<'a> {
    home: &'a Home,
    token: String,
    child: std::process::Child,
}

impl Drop for Web<'_> {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Home {
    fn new(tz: Option<&str>) -> Home {
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let h = Home { dir: tempfile::tempdir().unwrap(), tz: tz.map(str::to_string), port };
        std::fs::create_dir_all(h.at("home")).unwrap();
        let mut cfg = Config::load_or_init(&h.paths()).unwrap();
        cfg.web.port = port;
        cfg.check_updates = false;
        cfg.save(&h.paths()).unwrap();
        h
    }
    fn at(&self, p: &str) -> PathBuf {
        self.dir.path().join(p)
    }
    fn paths(&self) -> Paths {
        Paths { config_file: self.at("home/config.toml"), data_dir: self.at("home/data") }
    }
    fn command(&self, args: &[&str], lang: &str) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_hibernut"));
        c.args(args).env("HIBERNUT_HOME", self.at("home")).env("HIBERNUT_LANG", lang);
        for (var, dir) in [("CLAUDE_DIR", "claude"), ("CODEX_DIR", "codex"), ("AGY_CLI_DIR", "agy"), ("AGY_IDE_DIR", "agy-ide"), ("MODEL_DIR", "models")] {
            c.env(format!("HIBERNUT_{var}"), self.at(dir));
        }
        if let Some(tz) = &self.tz {
            c.env("TZ", tz);
        }
        c
    }
    fn cli(&self, args: &[&str], lang: &str) -> String {
        let out = self.command(args, lang).output().unwrap();
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap()
    }
    fn cli_json(&self, args: &[&str]) -> Value {
        serde_json::from_str(&self.cli(args, "en")).unwrap()
    }

    /// Lines of a Claude Code session in `project`.
    fn claude(&self, id: &str, project: &str, lines: &[Value]) {
        let body: String = lines
            .iter()
            .map(|l| {
                let mut l = l.clone();
                l["cwd"] = json!(project);
                l["sessionId"] = json!(id);
                l.to_string() + "\n"
            })
            .collect();
        write(&self.at("claude").join(hibernut::agents::claude::project_dir_name(project)).join(format!("{id}.jsonl")), &body);
    }
    fn agy(&self, id: &str, requests: &[Value]) {
        let body: String = requests.iter().map(|l| l.to_string() + "\n").collect();
        write(&self.at(&format!("agy/brain/{id}/.system_generated/logs/transcript_full.jsonl")), &body);
    }

    /// Start the web server and wait until it has read everything.
    fn web(&self) -> Web<'_> {
        let child = self.command(&["web", "--no-open"], "en").stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        for _ in 0..200 {
            if std::net::TcpStream::connect(("127.0.0.1", self.port)).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(40));
        }
        let web = Web { home: self, token: hibernut::web::load_token(&self.paths()).unwrap(), child };
        for _ in 0..400 {
            let o = web.get("/api/overview");
            if o["scanning"]["running"] == false && o["month_usage"]["ready"] == true {
                return web;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        panic!("the first scan didn't finish");
    }
}

impl Web<'_> {
    fn call(&self, path: &str) -> (u16, Value) {
        use std::io::{Read, Write};
        let port = self.home.port;
        let req = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\nCookie: hibernut={}\r\n\r\n", self.token);
        let mut last = None;
        // Loopback connections are now and then reset on macOS.
        for _ in 0..5 {
            let mut text = String::new();
            let done = std::net::TcpStream::connect(("127.0.0.1", port)).and_then(|mut s| {
                s.write_all(req.as_bytes())?;
                s.read_to_string(&mut text)
            });
            match done {
                Ok(_) => {
                    let (head, body) = text.split_once("\r\n\r\n").unwrap();
                    let status = head.split_whitespace().nth(1).unwrap().parse().unwrap();
                    return (status, serde_json::from_str(body).unwrap_or(Value::Null));
                }
                Err(e) => last = Some(e),
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("GET {path}: {last:?}");
    }
    fn get(&self, path: &str) -> Value {
        let (status, v) = self.call(path);
        assert_eq!(status, 200, "GET {path}: {v}");
        v
    }
}

fn write(p: &Path, data: &str) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, data).unwrap();
}

fn time(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms).unwrap().to_rfc3339()
}

fn claude_request(id: &str, ts: i64, model: &str, input: u64, output: u64) -> Value {
    json!({"type":"assistant","timestamp":time(ts),"requestId":id,"message":{"id":id,"model":model,
        "usage":{"input_tokens":input,"cache_read_input_tokens":500,"output_tokens":output},"content":[{"type":"text","text":format!("answer {id}")}]}})
}

fn agy_request(step: u64, ts: i64, model: &str, input: u64, output: u64) -> Value {
    json!({"step_index":step,"type":"PLANNER_RESPONSE","created_at":time(ts),"model":model,"input_tokens":input,"cache_read_tokens":70,"output_tokens":output,"content":"done"})
}

fn tokens(sum: &Value) -> u64 {
    sum["input"].as_u64().unwrap() + sum["output"].as_u64().unwrap()
}

/// Local midnight of this day (none of these tests' own zones skip it today).
fn midnight(d: NaiveDate) -> i64 {
    Local.from_local_datetime(&d.and_hms_opt(0, 0, 0).unwrap()).earliest().unwrap().timestamp_millis()
}

/// Now, but not so close to midnight that the test sees two different days.
fn safely_today() -> i64 {
    loop {
        let (now, today) = (now_ms(), Local::now().date_naive());
        if now - midnight(today) > 2_000 && midnight(today.succ_opt().unwrap()) - now > 120_000 {
            return now;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

const PROJECT: &str = "/w/ledger";
const OTHER: &str = "/w/site";
const SESSION: &str = "2c81d0e4-1111-4222-8333-944455556666";

/// The example of issue #9: 414.4K tokens in all, of which Antigravity 150,780
/// in 7 days and 130,310 today, none of those with a known price.
fn seed_example(h: &Home) -> i64 {
    let now = safely_today();
    h.agy(
        "8f0c2a7e-5b1d-4c3e-9a6f-0123456789ab",
        &[agy_request(1, now - 3 * DAY, "carbon-ultra-b-high", 20_000, 470), agy_request(2, now - 1000, "carbon-ultra-b-high", 100_000, 310), agy_request(3, now, "gemini-3.1-pro", 29_000, 1_000)],
    );
    let user = |ts, text: &str| json!({"type":"user","timestamp":time(ts),"message":{"role":"user","content":text}});
    h.claude(
        SESSION,
        PROJECT,
        &[
            user(now - 2 * DAY - 9000, "why?"),
            claude_request("a", now - 2 * DAY, "claude-opus-5-5", 100_000, 10_000),
            json!({"type":"user","timestamp":time(now - 2 * DAY + 5000),"message":{"role":"user","content":[{"type":"tool_result","content":"ok"}]}}),
            claude_request("b", now - 2 * DAY + 9000, "claude-opus-5-5", 50_000, 3_620),
            user(now - DAY, "and?"),
            claude_request("c", now - DAY + 1000, "/Users/jane/models/home-made.gguf", 40_000, 10_000),
        ],
    );
    h.claude(
        "91919191-1111-4222-8333-111111111111",
        OTHER,
        &[user(now - DAY, "hi"), claude_request("d", now - DAY + 1000, "claude-haiku-4-5", 30_000, 0), claude_request("e", now - DAY + 2000, "claude-haiku-4-5", 19_000, 1_000)],
    );
    now
}

/// What the share card, the page and the lists get for each filter.
#[test]
fn filters_cover_the_same_requests_everywhere() {
    let h = Home::new(None);
    let now = seed_example(&h);
    let web = h.web();

    let week = web.get("/api/usage?range=7d&agent=agy");
    assert_eq!((tokens(&week["total"]), &week["total"]["calls"]), (150_780, &json!(3)));
    assert_eq!((&week["total"]["cost_state"], &week["total"]["unpriced_calls"]), (&json!("unpriced"), &json!(3)));
    assert_eq!(week["agents"].as_array().unwrap().len(), 1);
    assert_eq!(week["models"].as_array().unwrap().iter().map(tokens).sum::<u64>(), 150_780);
    let today = web.get("/api/usage?range=today&agent=agy");
    assert_eq!((tokens(&today["total"]), &today["total"]["cost_state"]), (130_310, &json!("unpriced")));
    let date = |days: i64| Local.timestamp_millis_opt(now - days * DAY).unwrap().date_naive();
    assert_eq!((&today["start_date"], &today["end_date"]), (&json!(date(0).to_string()), &json!(date(0).to_string())));

    let all = web.get("/api/usage?range=7d");
    assert_eq!((tokens(&all["total"]), &all["total"]["calls"], &all["total"]["cost_state"]), (414_400, &json!(8), &json!("partial")));
    // From the first request on, for whatever is being counted.
    let start = |q: &str| web.get(&format!("/api/usage?range=all{q}"))["start_date"].clone();
    assert_eq!((start(""), start("&project=/w/site")), (json!(date(3).to_string()), json!(date(1).to_string())));
    let states = |list: &Value| -> Vec<(String, String)> {
        let text = |v: &Value| v.as_str().unwrap().to_string();
        list.as_array().unwrap().iter().map(|m| (text(m.get("label").unwrap_or(&m["agent"])), text(&m["cost_state"]))).collect()
    };
    let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
    assert_eq!(states(&all["agents"]), [pair("claude", "partial"), pair("agy", "unpriced")]);
    assert_eq!(
        states(&all["models"]),
        [pair("claude-opus-5-5", "priced"), pair("carbon-ultra-b", "unpriced"), pair("home-made.gguf", "unpriced"), pair("claude-haiku-4-5", "priced"), pair("gemini-3.1-pro", "unpriced")]
    );
    let buckets: Vec<&str> = all["buckets"].as_array().unwrap().iter().map(|b| b["cost_state"].as_str().unwrap()).collect();
    assert_eq!(buckets, ["none", "none", "none", "unpriced", "priced", "partial", "unpriced"]);

    // By project: the session list knows which one a request belongs to.
    let site = web.get("/api/usage?range=7d&project=/w/site");
    assert_eq!((tokens(&site["total"]), &site["total"]["cost_state"]), (50_000, &json!("priced")));
    let projects = web.get("/api/usage/projects?range=7d");
    assert_eq!(projects, json!({"items": [{"project": PROJECT, "tokens": 213_620, "calls": 3}, {"project": "", "tokens": 150_780, "calls": 3}, {"project": OTHER, "tokens": 50_000, "calls": 2}]}));
    assert_eq!(web.get("/api/usage/projects?range=today"), json!({"items": [{"project": "", "tokens": 130_310, "calls": 2}]}));
    assert_eq!(web.get("/api/usage/projects?range=7d&agent=codex"), json!({"items": []}));

    let list = |q: &str| {
        let v = web.get(&format!("/api/usage/requests?range=7d{q}"));
        let ids: Vec<String> = v["items"].as_array().unwrap().iter().map(|r| r["request"].as_str().unwrap().to_string()).collect();
        (ids, v["total"].as_u64().unwrap())
    };
    let ids = |v: &[&str], total: u64| (v.iter().map(|s| s.to_string()).collect::<Vec<_>>(), total);
    assert_eq!(list("&sort=cost"), ids(&["a", "b", "d", "e", "", "", "c", ""], 8), "no price: last");
    assert_eq!(list("&sort=cost&dir=asc"), ids(&["e", "d", "b", "a", "", "", "c", ""], 8), "no price: still last");
    assert_eq!(list("&sort=cost&project=/w/ledger"), ids(&["a", "b", "c"], 3));
    assert_eq!(list("&project=/w/ledger&unpriced=true"), ids(&["c"], 1));
    assert_eq!(list("&unpriced=true&limit=1").1, 4);
    let c = &web.get("/api/usage/requests?range=7d&unpriced=true&project=/w/ledger")["items"][0];
    assert_eq!((&c["project"], &c["session"], &c["cost_state"]), (&json!(PROJECT), &json!(format!("claude:{SESSION}")), &json!("unpriced")));
    // Asking for something unknown never means "everything".
    assert_eq!(web.call("/api/usage?agent=nobody").0, 400);
    assert_eq!(web.get("/api/usage?project=/w/nowhere")["total"]["cost_state"], "none");

    let detail = web.get(&format!("/api/session/claude:{SESSION}"));
    assert_eq!((&detail["usage"]["total"]["cost_state"], &detail["usage"]["models"][0]["cost_state"]), (&json!("partial"), &json!("priced")));

    // From a request to the message it wrote, counting tool messages too.
    let find = |ts: i64| web.get(&format!("/api/session/claude:{SESSION}/locate?ts={ts}"));
    let ts = |id: &str| {
        let v = web.get(&format!("/api/usage/requests?session=claude:{SESSION}"));
        let found = v["items"].as_array().unwrap().iter().find(|r| r["request"] == id).unwrap()["ts"].as_i64();
        found.unwrap()
    };
    assert_eq!(find(ts("a")), json!({"message_index": 1, "exact": true, "role": "assistant"}));
    assert_eq!(find(ts("b")), json!({"message_index": 3, "exact": true, "role": "assistant"}));
    assert_eq!(find(ts("c")), json!({"message_index": 5, "exact": true, "role": "assistant"}));
    assert_eq!(find(ts("b") + 1), json!({"message_index": 3, "exact": false, "role": "assistant"}));
    assert_eq!(find(0), json!({"message_index": null, "exact": false, "role": null}));
}

/// The words the command line uses for each of the four states.
#[test]
fn the_command_line_never_calls_an_unknown_cost_zero() {
    let h = Home::new(None);
    let nothing = h.cli(&["status"], "en");
    assert!(nothing.contains("Last 30 days usage: 0 tokens · 0 requests · —\n"), "{nothing}");
    assert_eq!(h.cli_json(&["status", "--json"])["month_usage"]["cost_state"], "none");

    seed_example(&h);
    let (en, zh) = (h.cli(&["status"], "en"), h.cli(&["status"], "zh"));
    // Opus: 150K × $4 + 13.62K × $20 + 1K cached × $0.2; Haiku: 49K × $1 + 1K × $5 + 1K cached × $0.1.
    assert!(en.contains("Last 30 days usage: 414.4K tokens · 8 requests · ≥$0.93 · 4 unpriced\n"), "{en}");
    assert!(zh.contains("近 30 天用量：414.4K tokens · 8 次请求 · ≥$0.93 · 4 次未计价\n"), "{zh}");

    let line = |args: &[&str], name: &str| {
        let out = h.cli(args, "en");
        out.lines().find(|l| l.trim_start().starts_with(name)).unwrap_or_else(|| panic!("{name}: {out}")).to_string()
    };
    assert!(line(&["usage"], "Total").ends_with(" ≥$0.93 · 4 unpriced"));
    assert!(line(&["usage"], "claude-haiku-4-5").ends_with(" ≈ $0.05"));
    assert!(line(&["usage", "--agent", "agy", "--range", "7d"], "Total").ends_with(" — · 3 unpriced"));
    let week = h.cli_json(&["usage", "--agent", "agy", "--range", "7d", "--json"]);
    assert_eq!((tokens(&week["total"]), &week["total"]["cost_state"]), (150_780, &json!("unpriced")));
    let requests = h.cli_json(&["usage", "--by", "request", "--json"]);
    assert_eq!(requests["items"].as_array().unwrap().iter().filter(|r| r["cost_state"] == "unpriced").count(), 4);
    let requests = h.cli(&["usage", "--by", "request"], "en");
    assert!(!requests.contains("$0.00 ") && requests.contains("≈ $0.6001"), "{requests}");
}

/// Everything from today is listed by the hour. Asked for "all", nothing else says which day that is.
#[test]
fn hours_of_all_have_their_date() {
    let h = Home::new(None);
    let now = safely_today();
    h.claude(SESSION, PROJECT, &[claude_request("a", now, "claude-opus-5-5", 100, 10)]);
    let at = |format: &str| Local.timestamp_millis_opt(now).unwrap().format(format).to_string();
    let rows = |range: &str| h.cli(&["usage", "--by", "day", "--range", range], "en");
    let (all, today, week) = (rows("all"), rows("today"), rows("7d"));
    assert!(all.contains(&format!("\n  {} ", at("%Y-%m-%d %H:00"))), "{all}");
    assert!(today.contains(&format!("\n  {} ", at("%H:00"))), "{today}");
    assert!(week.contains(&format!("\n  {} ", at("%Y-%m-%d"))), "{week}");
}

/// Requests right at the edges of today and of the last 30 days, seen from every
/// place that adds them up. `midnight`: today's; `start`: 29 days before it.
fn agree(tz: Option<&str>, now: i64, midnight: i64, start: i64) {
    let h = Home::new(tz);
    let (end, day) = (midnight + DAY, chrono::DateTime::from_timestamp_millis(now).unwrap());
    let sized = |id: &str, ts: i64, n: u64| claude_request(id, ts, "claude-opus-5-5", n, 0);
    h.claude(
        SESSION,
        PROJECT,
        &[sized("too old", start - 1, 1_000_000), sized("first", start, 1), sized("yesterday", midnight - 1, 20), sized("today", midnight, 300), sized("tomorrow", end, 5_000_000)],
    );
    h.agy("8f0c2a7e-5b1d-4c3e-9a6f-0123456789ab", &[agy_request(1, now, "carbon-ultra-b", 4_000, 0)]);

    let web = h.web();
    let page = web.get("/api/usage?range=30d");
    let what = format!("{tz:?} at {day}: {}", page["total"]);
    assert_eq!((tokens(&page["total"]), &page["total"]["calls"], &page["total"]["cost_state"]), (4321, &json!(4), &json!("partial")), "{what}");
    assert_eq!((&page["start_ms"], &page["end_ms"]), (&json!(start), &json!(end)), "{what}");
    assert_eq!(page["buckets"].as_array().unwrap().len(), 30, "{what}");
    assert_eq!(page["buckets"].as_array().unwrap().iter().map(tokens).sum::<u64>(), 4321, "{what}");
    assert_eq!((tokens(&page["buckets"][0]), tokens(&page["buckets"][29])), (1, 4300), "{what}");

    let overview = web.get("/api/overview?scan=0")["month_usage"].clone();
    let status = h.cli_json(&["status", "--json"])["month_usage"].clone();
    let usage = h.cli_json(&["usage", "--json"]);
    assert_eq!(overview, status, "{what}");
    assert_eq!(overview["tokens"], 4321, "{what}");
    for (k, v) in page["total"].as_object().unwrap() {
        assert_eq!((&overview[k], &usage["total"][k]), (v, v), "{k}, {what}");
    }
    for k in ["start_date", "end_date", "start_ms", "end_ms"] {
        assert_eq!((&overview[k], &usage[k]), (&page[k], &page[k]), "{k}, {what}");
    }
    let requests = web.get("/api/usage/requests?range=30d");
    assert_eq!(requests["total"], 4, "{what}");
    // 321 tokens and 1500 cached at Opus prices: $0.0016.
    let shown = [h.cli(&["status"], "en"), h.cli(&["usage"], "en")];
    assert!(shown.iter().all(|s| s.contains(">$0.00 · 1 unpriced")), "{shown:?}");

    let today = web.get("/api/usage?range=today");
    assert_eq!((tokens(&today["total"]), &today["start_ms"], &today["end_ms"]), (4300, &json!(midnight), &json!(end)), "{what}");
    assert_eq!((&today["start_date"], &today["end_date"]), (&page["end_date"], &page["end_date"]), "{what}");
}

#[test]
fn every_place_agrees_on_the_last_30_days() {
    let now = safely_today();
    let today = Local.timestamp_millis_opt(now).unwrap().date_naive();
    // Where the clocks change today, "tomorrow" isn't 24 hours away; the zones below cover that.
    if midnight(today.succ_opt().unwrap()) - midnight(today) == DAY {
        agree(None, now, midnight(today), midnight(today - chrono::Days::new(29)));
    }
}

/// The same in made-up time zones where it's just past or almost midnight, and
/// where the clocks changed within the 30 days. Only Unix takes a zone from `TZ`.
#[cfg(unix)]
#[test]
fn every_place_agrees_around_midnight_and_clock_changes() {
    use chrono::Datelike;
    const HOUR: i64 = 3_600_000;
    /// How `TZ` writes an offset: positive to the west.
    fn west(offset: i64) -> String {
        let s = -offset / 1000;
        format!("{}{}:{:02}:{:02}", if s < 0 { "-" } else { "" }, s.abs() / 3600, s.abs() / 60 % 60, s.abs() % 60)
    }
    // An offset (whole seconds) at which the clock now shows `at`.
    let now = now_ms();
    let offset_for = |at: i64| {
        let o = (at - now).rem_euclid(DAY) / 1000 * 1000;
        if o > 12 * HOUR { o - DAY } else { o }
    };
    let midnight = |offset: i64| (now + offset).div_euclid(DAY) * DAY - offset;

    for at in [5 * 60_000, DAY - 30 * 60_000] {
        let o = offset_for(at);
        agree(Some(&format!("HBN{}", west(o))), now, midnight(o), midnight(o) - 29 * DAY);
    }
    // Clocks went forward or back `ago` days ago: at 2:00, forward at midnight itself (which that day then
    // doesn't have), or back from 1:00 to midnight (which it then has twice, and starts at the first).
    // Before that, midnight came an hour later or earlier.
    let o = offset_for(12 * HOUR);
    let date = |ago: i64| chrono::DateTime::from_timestamp_millis(now + o - ago * DAY).unwrap().date_naive();
    for (ago, hour, forward) in [(10, 2, true), (10, 2, false), (29, 0, true), (29, 1, false)] {
        let (changed, other) = (date(ago).ordinal0(), (date(ago).ordinal0() + 180) % 365);
        let (standard, summer) = if forward { (o - HOUR, o) } else { (o, o + HOUR) };
        let (starts, ends) = if forward { (format!("{changed}/{hour}"), format!("{other}/2")) } else { (format!("{other}/2"), format!("{changed}/{hour}")) };
        let tz = format!("HBS{}HBD{},{starts},{ends}", west(standard), west(summer));
        let start = midnight(o) - 29 * DAY + if forward { HOUR } else { -HOUR };
        agree(Some(&tz), now, midnight(o), start);
    }
}
