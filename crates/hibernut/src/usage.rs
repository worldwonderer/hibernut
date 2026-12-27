//! Token and model statistics, read from the agents' own session files.
//!
//! Every model request becomes one row in `usage_events`, keyed by an id that
//! stays the same wherever the request is written down: Claude Code repeats a
//! message on several lines while it streams, and forked or copied sessions
//! carry their parent's history. Adding lines up instead would count some
//! requests two or three times.
//!
//! Rows hold counts only (no text) and outlive the files they came from, so
//! the numbers don't drop when a session is moved out or its tool cleans up.

use crate::agents::{codex, stat, AgentKind, FileStat, Root};
use crate::index::Index;
use anyhow::Result;
use chrono::{Datelike, Local, NaiveDate, TimeZone};
use memchr::memmem;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Read};

/// Bump when reading changes, so every file is read again. Known requests only
/// ever grow (see `Index::add_usage`): to correct them, also clear those.
pub const USAGE_VERSION: &str = "1";

/// One model request. Token kinds don't overlap: the whole prompt is
/// `input + cache_read + cache_write`, and `output` includes `reasoning`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Event {
    pub id: [u8; 16],
    pub ts: i64,
    pub model: String,
    pub input: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    /// The part of `cache_write` kept for an hour (priced higher).
    pub cache_write_1h: u64,
    pub output: u64,
    pub reasoning: u64,
    /// 1 in the faster, pricier mode, 2 in Codex's "ultrafast".
    pub fast: u8,
    /// Thinking effort, "" if not recorded.
    pub effort: String,
    /// "" for the conversation itself, or "subagent", "background" (`codex exec`
    /// and other helpers), "compact" (summarizing a long conversation).
    pub kind: String,
    /// The vendor's id for the request, "" if not recorded.
    pub request: String,
    /// From asking to the end of the answer, 0 if it can't be told.
    pub ms: i64,
}

impl Event {
    pub fn total(&self) -> u64 {
        self.prompt() + self.output
    }
    fn prompt(&self) -> u64 {
        self.input + self.cache_read + self.cache_write
    }
}

/// A file with token counts in it, and the session it belongs to.
#[derive(Debug, Clone)]
pub struct Source {
    pub agent: AgentKind,
    pub root: String,
    pub path: std::path::PathBuf,
    pub stat: FileStat,
    pub session: String,
}

const AGY_LOG: &str = "/.system_generated/logs/transcript_full.jsonl";

/// Whether a session file (path relative to its root) can hold token counts.
pub fn is_source(agent: AgentKind, rel: &str) -> bool {
    match agent {
        AgentKind::Claude => rel.ends_with(".jsonl"),
        AgentKind::Codex => rel.rsplit('/').next().is_some_and(|n| n.starts_with("rollout-") && codex::id_from_name(n).is_some()),
        AgentKind::Agy => rel.starts_with("brain/") && rel.ends_with(AGY_LOG),
    }
}

/// Every file with token counts under `root`. Unlike the session list this
/// includes sub-agents and Codex's background runs: they use tokens too.
pub fn sources(root: &Root) -> Vec<Source> {
    let mut stats: Vec<FileStat> = vec![];
    match root.agent {
        AgentKind::Claude => crate::agents::walk_files(&root.path, &root.path, &mut stats),
        AgentKind::Codex => {
            for sub in ["sessions", "archived_sessions"] {
                crate::agents::walk_files(&root.path, &root.path.join(sub), &mut stats);
            }
        }
        // The brain folders hold plenty of other files; go straight to the logs.
        AgentKind::Agy => {
            for e in std::fs::read_dir(root.path.join("brain")).into_iter().flatten().flatten() {
                stats.extend(stat(&root.path, &e.path().join(&AGY_LOG[1..])));
            }
        }
    }
    stats.retain(|f| is_source(root.agent, &f.rel));
    let mut out: Vec<Source> = stats
        .into_iter()
        .map(|stat| {
            let mut parts = stat.rel.split('/');
            let session = match root.agent {
                // <project>/<session>.jsonl or <project>/<session>/…
                AgentKind::Claude => parts.nth(1).map(|s| s.strip_suffix(".jsonl").unwrap_or(s).to_string()),
                AgentKind::Codex => parts.next_back().and_then(codex::id_from_name),
                AgentKind::Agy => parts.nth(1).map(str::to_string),
            };
            Source { agent: root.agent, root: root.label.clone(), path: root.path.join(&stat.rel), session: session.unwrap_or_default(), stat }
        })
        .collect();
    if root.agent == AgentKind::Codex {
        // A spawned thread counts towards the session that started it, however deep.
        let parents: HashMap<String, String> =
            out.iter().filter_map(|s| codex::parent_thread(&s.path).map(|p| (s.session.clone(), p))).collect();
        for s in &mut out {
            for _ in 0..16 {
                match parents.get(&s.session) {
                    Some(p) => s.session = p.clone(),
                    None => break,
                }
            }
        }
    }
    out
}

// ---------------------------------------------------------------- reading

fn event_id(kind: &str, parts: &[&str]) -> [u8; 16] {
    let mut h = blake3::Hasher::new();
    h.update(kind.as_bytes());
    for p in parts {
        h.update(&(p.len() as u64).to_le_bytes());
        h.update(p.as_bytes());
    }
    h.finalize().as_bytes()[..16].try_into().unwrap()
}

/// Read a session file's requests (zstd-compressed or not). `mtime` stands in
/// for lines without a time.
pub fn read(agent: AgentKind, r: &mut dyn Read, mtime: i64) -> std::io::Result<Vec<Event>> {
    let mut r = BufReader::with_capacity(1 << 20, r);
    let zst = r.fill_buf()?.starts_with(&[0x28, 0xB5, 0x2F, 0xFD]);
    if zst {
        let mut d = zstd::stream::Decoder::with_buffer(r)?;
        d.window_log_max(31)?;
        read_lines(agent, &mut BufReader::with_capacity(1 << 20, d), mtime)
    } else {
        read_lines(agent, &mut r, mtime)
    }
}

pub fn read_source(s: &Source) -> std::io::Result<Vec<Event>> {
    read(s.agent, &mut std::fs::File::open(&s.path)?, s.stat.mtime)
}

fn read_lines(agent: AgentKind, r: &mut dyn BufRead, mtime: i64) -> std::io::Result<Vec<Event>> {
    let mut out = Events { mtime, ..Default::default() };
    let mut cx = CodexState::default();
    let mut cc = ClaudeState::default();
    let mut agy_model = String::new();
    let claude = memmem::Finder::new(b"\"usage\"");
    let agy = memmem::Finder::new(b"\"output_tokens\"");
    let mut line = Vec::new();
    loop {
        // Don't hold on to the buffer of a rare huge line (tool outputs).
        if line.capacity() > 8 << 20 {
            line = Vec::new();
        }
        line.clear();
        if r.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        // Most lines have no counts; skip them without parsing.
        match agent {
            AgentKind::Claude if claude.find(&line).is_some() => claude_line(&mut out, &mut cc, &line),
            AgentKind::Claude => claude_timing(&mut cc, &line),
            AgentKind::Codex if codex_relevant(&line) => codex_line(&mut out, &mut cx, &line),
            AgentKind::Codex => codex_timing(&mut cx, &line),
            AgentKind::Agy if agy.find(&line).is_some() => agy_line(&mut out, &mut agy_model, &line),
            _ => {}
        }
    }
    Ok(out.list)
}

#[derive(Default)]
struct Events {
    list: Vec<Event>,
    at: HashMap<[u8; 16], usize>,
    mtime: i64,
}

impl Events {
    /// Add a request, or update it if this line knows more about it.
    fn add(&mut self, mut e: Event, ts: &str) {
        if e.total() == 0 {
            return;
        }
        e.ts = match crate::transcript::parse_ts(ts) {
            0 => self.mtime,
            t => t,
        };
        match self.at.get(&e.id) {
            Some(&i) => {
                let old = &mut self.list[i];
                e.ms = e.ms.max(old.ms);
                old.ms = e.ms;
                if e.total() > old.total() {
                    e.ts = old.ts;
                    *old = e;
                }
            }
            None => {
                self.at.insert(e.id, self.list.len());
                self.list.push(e);
            }
        }
    }
}

fn num(v: &Value, k: &str) -> u64 {
    v[k].as_u64().unwrap_or(0)
}

/// When requests were sent, to tell how long they took.
#[derive(Default)]
struct ClaudeState {
    /// `api-request` lines (recent versions): id → time.
    sent: HashMap<String, i64>,
    /// Otherwise, the last thing the model was given before it answered.
    last_user: i64,
    began: HashMap<[u8; 16], i64>,
}

/// The string after `key` (`"name":"`) in the first part of a line, without parsing it.
fn peek<'a>(line: &'a [u8], key: &[u8]) -> Option<&'a str> {
    let head = &line[..line.len().min(1024)];
    let rest = &head[memmem::find(head, key)? + key.len()..];
    std::str::from_utf8(&rest[..memchr::memchr(b'"', rest)?]).ok()
}

fn claude_timing(st: &mut ClaudeState, line: &[u8]) {
    #[derive(Deserialize)]
    struct Line {
        #[serde(rename = "type", default)]
        ty: String,
        id: Option<String>,
        timestamp: Option<String>,
    }
    let sent = line.starts_with(b"{\"type\":\"api-request\",");
    if !sent && (!st.sent.is_empty() || memmem::find(line, b"\"type\":\"user\"").is_none()) {
        return;
    }
    let Ok(l) = serde_json::from_slice::<Line>(line) else { return };
    let ts = crate::transcript::parse_ts(l.timestamp.as_deref().unwrap_or(""));
    match (l.ty.as_str(), l.id) {
        ("api-request", Some(id)) => _ = st.sent.insert(id, ts),
        ("user", _) => st.last_user = ts,
        _ => {}
    }
}

fn claude_line(out: &mut Events, st: &mut ClaudeState, line: &[u8]) {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Line {
        #[serde(rename = "type", default)]
        ty: String,
        timestamp: Option<String>,
        request_id: Option<String>,
        request_ref: Option<String>,
        uuid: Option<String>,
        effort: Option<String>,
        #[serde(default)]
        is_sidechain: bool,
        message: Option<Message>,
    }
    #[derive(Deserialize)]
    struct Message {
        id: Option<String>,
        model: Option<String>,
        #[serde(default)]
        usage: Value,
    }
    let Ok(l) = serde_json::from_slice::<Line>(line) else { return };
    if l.ty != "assistant" {
        // A prompt or a tool's output that happens to mention "usage".
        return claude_timing(st, line);
    }
    let Some(m) = l.message else { return };
    let model = m.model.unwrap_or_default();
    if model == "<synthetic>" {
        return;
    }
    let id = match (m.id.as_deref(), l.uuid.as_deref()) {
        (Some(id), _) if !id.is_empty() => event_id("claude", &[id, l.request_id.as_deref().unwrap_or("")]),
        (_, Some(uuid)) => event_id("claude-line", &[uuid]),
        _ => return,
    };
    let u = &m.usage;
    let ts = l.timestamp.unwrap_or_default();
    let sent = l.request_ref.and_then(|r| st.sent.get(&r).copied());
    let began = *st.began.entry(id).or_insert(match sent {
        Some(t) => t,
        // `last_user` isn't kept up to date in files that say when requests were sent.
        None if st.sent.is_empty() => st.last_user,
        None => 0,
    });
    let cache_write = num(u, "cache_creation_input_tokens");
    let e = Event {
        id,
        model,
        input: num(u, "input_tokens"),
        cache_read: num(u, "cache_read_input_tokens"),
        cache_write,
        cache_write_1h: num(&u["cache_creation"], "ephemeral_1h_input_tokens").min(cache_write),
        output: num(u, "output_tokens"),
        reasoning: num(&u["output_tokens_details"], "thinking_tokens"),
        fast: (u["speed"] == "fast") as u8,
        effort: l.effort.unwrap_or_default(),
        kind: if l.is_sidechain { "subagent".into() } else { String::new() },
        request: l.request_id.or(m.id).unwrap_or_default(),
        ms: elapsed(began, &ts),
        ts: 0,
    };
    out.add(e, &ts);
}

/// From `began` to `ts`; 0 when either is unknown.
fn elapsed(began: i64, ts: &str) -> i64 {
    match (began, crate::transcript::parse_ts(ts)) {
        (0, _) | (_, 0) => 0,
        (a, b) => (b - a).max(0),
    }
}

/// The line types that matter are short or name themselves near the start.
fn codex_relevant(line: &[u8]) -> bool {
    let head = &line[..line.len().min(4096)];
    [&b"\"token_usage_record\""[..], b"\"token_count\"", b"\"turn_context\"", b"\"session_meta\"", b"\"thread_settings_applied\"", b"\"type\":\"compacted\""].iter().any(|k| memmem::find(head, k).is_some())
}

/// Codex writes each request as a `token_usage_record` (with the response's
/// id) and then again in a running `token_count`. Older versions only have
/// the latter, and only the former includes compaction requests.
#[derive(Default)]
struct CodexState {
    model: String,
    /// When the conversation began, before any forks: names it across copies.
    origin: String,
    total: Value,
    /// Records whose `token_count` hasn't come by yet.
    recent: VecDeque<[u64; 5]>,
    effort: String,
    fast: u8,
    kind: Option<&'static str>,
    /// The last thing the model was given (a prompt, a tool's output).
    asked: i64,
    /// While it answers: what `asked` was at the start, and its latest item.
    answering: Option<(i64, String)>,
    /// A tool's output came before the answer was counted (older versions).
    moved_on: bool,
}

impl CodexState {
    /// How long the answer counted at `ts` took; ready for the next one.
    fn took(&mut self, ts: &str) -> i64 {
        let ms = match self.answering.take() {
            Some((began, last)) => elapsed(began, if self.moved_on { &last } else { ts }),
            None => elapsed(self.asked, ts),
        };
        // Unless it was given something new, the next answer starts now.
        if !std::mem::take(&mut self.moved_on) {
            self.asked = self.asked.max(crate::transcript::parse_ts(ts));
        }
        ms
    }
}

/// Follow what the model is given and answers, from the start of each line only.
fn codex_timing(st: &mut CodexState, line: &[u8]) {
    let (Some(ts), Some(item)) = (peek(line, b"\"timestamp\":\""), peek(line, b"\"payload\":{\"type\":\"")) else { return };
    let given = match item {
        "task_started" => {
            st.answering = None;
            true
        }
        _ if memmem::find(&line[..line.len().min(256)], b"\"type\":\"response_item\"").is_none() => return,
        "message" => peek(line, b"\"role\":\"").is_some_and(|r| r != "assistant"),
        "agent_message" => true,
        t if t.ends_with("_output") => true,
        t if t == "reasoning" || t.ends_with("_call") => false,
        _ => return,
    };
    if given {
        st.asked = crate::transcript::parse_ts(ts);
        st.moved_on = st.answering.is_some();
    } else {
        let began = st.answering.take().map_or(st.asked, |a| a.0);
        st.answering = Some((began, ts.to_string()));
    }
}

const CODEX_KEYS: [&str; 5] = ["input_tokens", "cached_input_tokens", "cache_write_input_tokens", "output_tokens", "reasoning_output_tokens"];

fn codex_counts(v: &Value) -> [u64; 5] {
    CODEX_KEYS.map(|k| num(v, k))
}

fn codex_line(out: &mut Events, st: &mut CodexState, line: &[u8]) {
    // Holds the whole new history; only the request it came from matters.
    if memmem::find(&line[..line.len().min(256)], b"\"type\":\"compacted\"").is_some() {
        #[derive(Deserialize)]
        struct Line {
            payload: Compacted,
        }
        #[derive(Deserialize)]
        struct Compacted {
            compaction_response_id: Option<String>,
        }
        let id = serde_json::from_slice::<Line>(line).ok().and_then(|l| l.payload.compaction_response_id).filter(|i| !i.is_empty());
        if let Some(e) = id.and_then(|id| out.list.iter_mut().rev().take(8).find(|e| e.request == id)) {
            e.kind = "compact".into();
        }
        return;
    }
    let Ok(v) = serde_json::from_slice::<Value>(line) else { return };
    let p = &v["payload"];
    let ts = v["timestamp"].as_str().unwrap_or("");
    // Codex counts cached tokens as part of the input.
    let event = |id, model: &str, [input, read, write, output, reasoning]: [u64; 5]| {
        let read = read.min(input);
        let write = write.min(input - read);
        Event { id, model: model.into(), input: input - read - write, cache_read: read, cache_write: write, output, reasoning, ..Default::default() }
    };
    let (kind, fast) = (st.kind.unwrap_or("").to_string(), st.fast);
    match v["type"].as_str().unwrap_or("") {
        // A fork lists its own header first, then those it was copied from.
        "session_meta" if out.list.is_empty() => {
            st.kind.get_or_insert(codex::source_name(&p["source"]));
            if let Some(o) = p["timestamp"].as_str().or(p["id"].as_str()) {
                st.origin = o.to_string();
            }
        }
        "turn_context" => {
            if let Some(m) = p["model"].as_str().filter(|m| !m.is_empty()) {
                st.model = m.to_string();
            }
            st.effort = p["effort"].as_str().unwrap_or("").to_string();
        }
        "event_msg" if p["type"] == "thread_settings_applied" => {
            if let Some(tier) = p["thread_settings"].get("service_tier") {
                st.fast = match tier.as_str() {
                    Some("priority" | "fast") => 1,
                    Some("ultrafast") => 2,
                    _ => 0,
                };
            }
        }
        "token_usage_record" => {
            let u = codex_counts(&p["usage"]);
            let id = match p["response_id"].as_str().filter(|r| !r.is_empty()) {
                Some(r) => event_id("codex", &[r]),
                None => event_id("codex-record", &[&st.origin, ts, &format!("{u:?}")]),
            };
            let model = p["model"].as_str().filter(|m| !m.is_empty()).unwrap_or(&st.model).to_string();
            let request = p["response_id"].as_str().unwrap_or("").to_string();
            out.add(Event { effort: st.effort.clone(), kind, fast, request, ms: st.took(ts), ..event(id, &model, u) }, ts);
            st.recent.push_back(u);
            if st.recent.len() > 8 {
                st.recent.pop_front();
            }
        }
        "event_msg" if p["type"] == "token_count" => {
            let info = &p["info"];
            let total = &info["total_token_usage"];
            // Repeated as-is when only the rate limits changed.
            if !total.is_object() || *total == st.total {
                return;
            }
            let before = codex_counts(&st.total);
            st.total = total.clone();
            let now = codex_counts(total);
            let u = if info["last_token_usage"].is_object() {
                codex_counts(&info["last_token_usage"])
            } else {
                std::array::from_fn(|i| now[i].saturating_sub(before[i]))
            };
            if let Some(i) = st.recent.iter().position(|r| *r == u) {
                st.recent.drain(..=i);
                return;
            }
            let id = event_id("codex-count", &[&st.origin, &format!("{now:?}{u:?}")]);
            out.add(Event { effort: st.effort.clone(), kind, fast, ms: st.took(ts), ..event(id, &st.model, u) }, ts);
        }
        _ => {}
    }
}

/// Steps that call a model say how many tokens they used. A `CHECKPOINT`
/// (summarizing a conversation that got too long) does too but names no
/// model, so it goes to the one the conversation was using.
fn agy_line(out: &mut Events, current: &mut String, line: &[u8]) {
    #[derive(Deserialize)]
    struct Line {
        #[serde(rename = "type", default)]
        ty: String,
        step_index: Option<i64>,
        created_at: Option<String>,
        model: Option<String>,
        input_tokens: Option<u64>,
        cache_read_tokens: Option<u64>,
        output_tokens: Option<u64>,
    }
    let Ok(l) = serde_json::from_slice::<Line>(line) else { return };
    let (Some(output), ts) = (l.output_tokens, l.created_at.unwrap_or_default()) else { return };
    let (input, cache_read) = (l.input_tokens.unwrap_or(0), l.cache_read_tokens.unwrap_or(0));
    let id = event_id("agy", &[&ts, &format!("{:?} {input} {cache_read} {output}", l.step_index)]);
    if let Some(m) = l.model.filter(|m| !m.is_empty()) {
        *current = m;
    }
    let effort = agy_effort(current).map_or("", |e| &e[1..]).to_string();
    let kind = if l.ty == "CHECKPOINT" { "compact".into() } else { String::new() };
    out.add(Event { id, model: current.clone(), input, cache_read, output, effort, kind, ..Default::default() }, &ts);
}

// ------------------------------------------------------------ names, prices

/// Antigravity puts the thinking effort at the end of the model's name.
fn agy_effort(model: &str) -> Option<&'static str> {
    ["-minimal", "-low", "-medium", "-xhigh", "-high", "-max"].into_iter().find(|e| model.ends_with(e))
}

/// The model behind a name as an agent writes it: `claude-opus-4-5-20251101`
/// → `claude-opus-4-5`, and Antigravity's `gemini-4-neon-high` → `gemini-4-neon`.
pub fn model_name(agent: AgentKind, raw: &str) -> String {
    let mut m = raw.trim();
    m = m.strip_suffix("[1m]").unwrap_or(m);
    if agent == AgentKind::Agy {
        if let Some(rest) = agy_effort(m).and_then(|e| m.strip_suffix(e)) {
            m = rest.strip_suffix("-tiered").unwrap_or(rest);
        }
    }
    if let Some((rest, date)) = m.rsplit_once('-') {
        if date.len() == 8 && date.starts_with("20") && date.bytes().all(|b| b.is_ascii_digit()) {
            m = rest;
        }
    }
    m.to_string()
}

/// USD per million tokens.
#[derive(Clone, Copy)]
struct Rate {
    input: f64,
    read: f64,
    write: f64,
    write_1h: f64,
    output: f64,
}

/// Standard list prices from the vendors' pricing pages, checked 2026-12-27:
/// (model, input, cache read, output, long-prompt tier). A model that isn't
/// here shows no cost rather than a guess.
/// platform.claude.com/docs/en/about-claude/pricing,
/// developers.openai.com/api/docs/pricing, aistudio.google.com/docs/pricing
const PRICES: &[(&str, f64, f64, f64, Tier)] = &[
    ("claude-fable-5-2", 8.0, 0.2, 40.0, Tier::Flat),
    ("claude-fable-5-1", 10.0, 0.25, 50.0, Tier::Flat),
    ("claude-fable-5", 10.0, 1.0, 50.0, Tier::Flat),
    ("claude-mythos-5-2", 8.0, 0.2, 40.0, Tier::Flat),
    ("claude-mythos-5-1", 10.0, 0.25, 50.0, Tier::Flat),
    ("claude-mythos-5", 10.0, 1.0, 50.0, Tier::Flat),
    ("claude-opus-5-6", 4.0, 0.2, 20.0, Tier::Flat),
    ("claude-opus-5-5", 4.0, 0.2, 20.0, Tier::Flat),
    ("claude-opus-5", 5.0, 0.5, 25.0, Tier::Flat),
    ("claude-opus-4-8", 5.0, 0.5, 25.0, Tier::Flat),
    ("claude-opus-4-7", 5.0, 0.5, 25.0, Tier::Flat),
    ("claude-opus-4-6", 5.0, 0.5, 25.0, Tier::Flat),
    ("claude-opus-4-5", 5.0, 0.5, 25.0, Tier::Flat),
    ("claude-opus-4-1", 15.0, 1.5, 75.0, Tier::Flat),
    ("claude-opus-4", 15.0, 1.5, 75.0, Tier::Flat),
    ("claude-sonnet-5-6", 2.0, 0.1, 10.0, Tier::Flat),
    ("claude-sonnet-5-5", 2.0, 0.1, 10.0, Tier::Flat),
    ("claude-sonnet-5", 2.0, 0.2, 10.0, Tier::Flat),
    ("claude-sonnet-4-6", 3.0, 0.3, 15.0, Tier::Flat),
    ("claude-sonnet-4-5", 3.0, 0.3, 15.0, Tier::Flat),
    ("claude-sonnet-4", 3.0, 0.3, 15.0, Tier::Flat),
    ("claude-haiku-5-5", 0.1, 0.01, 0.5, Tier::Above(100_000, 5.0, 5.0)),
    ("claude-haiku-4-5", 1.0, 0.1, 5.0, Tier::Flat),
    ("gpt-6.3-astra", 8.0, 0.4, 40.0, OPENAI_LONG),
    ("gpt-6.2-astra", 8.0, 0.4, 40.0, OPENAI_LONG),
    ("gpt-6-astra", 10.0, 1.0, 50.0, OPENAI_LONG),
    ("gpt-6.2-sol", 2.0, 0.1, 10.0, OPENAI_LONG),
    ("gpt-6.1-sol", 2.0, 0.1, 10.0, OPENAI_LONG),
    ("gpt-6-sol", 2.0, 0.2, 10.0, OPENAI_LONG),
    ("gpt-6.1-terra", 1.0, 0.05, 5.0, OPENAI_LONG),
    ("gpt-6-luna", 0.1, 0.01, 0.5, OPENAI_LONG),
    ("gpt-5.6-sol", 5.0, 0.5, 30.0, OPENAI_LONG),
    ("gpt-5.6-terra", 2.0, 0.2, 12.0, OPENAI_LONG),
    ("gpt-5.6-luna", 0.2, 0.02, 1.2, OPENAI_LONG),
    ("gpt-5.5", 5.0, 0.5, 30.0, OPENAI_LONG),
    ("gpt-5.4", 2.5, 0.25, 15.0, OPENAI_LONG),
    ("gpt-5.4-mini", 0.75, 0.075, 4.5, Tier::Flat),
    ("gpt-5.4-nano", 0.2, 0.02, 1.25, Tier::Flat),
    ("gpt-5.3-codex", 1.75, 0.175, 14.0, Tier::Flat),
    ("gpt-5.2", 1.75, 0.175, 14.0, Tier::Flat),
    ("gpt-5.1", 1.25, 0.125, 10.0, Tier::Flat),
    ("gemini-4-carbon", 4.0, 0.2, 20.0, Tier::Flat),
    ("gemini-4-neon", 3.0, 0.15, 15.0, Tier::Flat),
    ("gemini-4-hydrogen", 1.5, 0.075, 7.5, Tier::Flat),
    ("gemini-helium", 1.5, 0.075, 7.5, Tier::Flat),
];

/// Some models charge the whole request more once its prompt is long enough.
#[derive(Clone, Copy)]
enum Tier {
    Flat,
    /// (prompt tokens, input and cache multiplier, output multiplier)
    Above(u64, f64, f64),
}
const OPENAI_LONG: Tier = Tier::Above(272_000, 2.0, 1.5);

fn rate(model: &str, prompt: u64) -> Option<Rate> {
    let &(_, input, read, output, tier) = PRICES.iter().find(|p| p.0 == model)?;
    let (mi, mo) = match tier {
        Tier::Above(n, mi, mo) if prompt > n => (mi, mo),
        _ => (1.0, 1.0),
    };
    let input = input * mi;
    // Writing to the cache costs 1.25× the input price, or 2× to keep it for an hour.
    Some(Rate { input, read: read * mi, write: input * 1.25, write_1h: input * 2.0, output: output * mo })
}

/// What a request costs at list price, in USD.
fn cost(e: &Event, model: &str) -> Option<f64> {
    let r = rate(model, e.prompt())?;
    let sum = e.input as f64 * r.input
        + e.cache_read as f64 * r.read
        + (e.cache_write - e.cache_write_1h.min(e.cache_write)) as f64 * r.write
        + e.cache_write_1h as f64 * r.write_1h
        + e.output as f64 * r.output;
    Some(sum * speed_price(model, e.fast, e.ts)? / 1e6)
}

/// How many times the standard price the faster modes cost.
fn speed_price(model: &str, fast: u8, ts: i64) -> Option<f64> {
    const PROMOTION_ENDS: i64 = 1_803_888_000_000; // 2027-03-01, Pacific time
    match (fast, model) {
        (0, _) => Some(1.0),
        (1, "gpt-5.5") => Some(2.5),
        (1, _) => Some(2.0),
        (_, "gpt-6.2-astra" | "gpt-6.2-sol") if ts < PROMOTION_ENDS => Some(3.0),
        (_, "gpt-6.2-astra" | "gpt-6.2-sol" | "gpt-6.1-sol" | "gpt-6-astra") => Some(6.0),
        _ => None,
    }
}

// ---------------------------------------------------------------- reports

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Range {
    Today,
    /// This many days, today included.
    Days(u32),
    All,
}

impl Range {
    /// "today", "all", or a number of days such as "7d" or "30".
    pub fn parse(s: &str) -> Option<Range> {
        match s.trim().to_ascii_lowercase().as_str() {
            "today" => Some(Range::Today),
            "all" => Some(Range::All),
            d => d.strip_suffix('d').unwrap_or(d).parse().ok().filter(|n| (1..=3660).contains(n)).map(Range::Days),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Sum {
    /// Prompt tokens that didn't come from the cache, cache writes included.
    pub input: u64,
    pub cache_read: u64,
    /// The part of `input` written to the cache.
    pub cache_write: u64,
    pub output: u64,
    /// The part of `output` spent thinking (Antigravity doesn't say).
    pub reasoning: u64,
    pub calls: u64,
    /// USD at list price, for the calls whose model has a known price.
    pub cost: f64,
    pub unpriced_calls: u64,
}

impl Sum {
    fn add(&mut self, e: &Event, cost: Option<f64>) {
        self.input += e.input + e.cache_write;
        self.cache_read += e.cache_read;
        self.cache_write += e.cache_write;
        self.output += e.output;
        self.reasoning += e.reasoning;
        self.calls += 1;
        match cost {
            Some(c) => self.cost += c,
            None => self.unpriced_calls += 1,
        }
    }
    /// Tokens processed fresh: everything but cache reads.
    pub fn tokens(&self) -> u64 {
        self.input + self.output
    }
    /// Share of the prompt that came from the cache.
    pub fn hit_rate(&self) -> f64 {
        self.cache_read as f64 / ((self.cache_read + self.input) as f64).max(1.0)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ModelSum {
    /// Empty when the agent didn't record it.
    pub model: String,
    pub agents: Vec<AgentKind>,
    #[serde(flatten)]
    pub sum: Sum,
}

#[derive(Debug, Clone, Serialize)]
pub struct AgentSum {
    pub agent: AgentKind,
    pub name: &'static str,
    #[serde(flatten)]
    pub sum: Sum,
}

#[derive(Debug, Clone, Serialize)]
pub struct Bucket {
    /// Local start of the hour, day or month (ms).
    pub start: i64,
    #[serde(flatten)]
    pub sum: Sum,
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    /// "hour", "day" or "month".
    pub unit: &'static str,
    pub total: Sum,
    pub buckets: Vec<Bucket>,
    /// Most tokens first.
    pub models: Vec<ModelSum>,
    pub agents: Vec<AgentSum>,
}

/// Local midnight (or the first moment after it, where clocks skip midnight).
fn day_start(d: NaiveDate) -> i64 {
    (0..4)
        .find_map(|h| Local.from_local_datetime(&d.and_hms_opt(h, 0, 0)?).earliest())
        .map(|t| t.timestamp_millis())
        .unwrap_or_else(|| d.and_hms_opt(0, 0, 0).unwrap_or_default().and_utc().timestamp_millis())
}

fn local_date(ms: i64) -> NaiveDate {
    Local.timestamp_millis_opt(ms).earliest().map(|t| t.date_naive()).unwrap_or_default()
}

const HOUR: i64 = 3_600_000;
/// Older than any of these tools: a broken clock, not a real request.
const EPOCH: i64 = 1_704_067_200_000; // 2024-01-01

/// Bucket starts for `range`, oldest first; `first` is the oldest event.
fn bucket_starts(range: Range, now: i64, first: i64) -> (&'static str, Vec<i64>) {
    let today = local_date(now);
    let days = |from: NaiveDate| from.iter_days().take_while(|d| *d <= today).map(day_start).collect::<Vec<_>>();
    match range {
        Range::Today => {
            let (a, b) = (day_start(today), day_start(today.succ_opt().unwrap_or(today)));
            ("hour", (0..).map(|h| a + h * HOUR).take_while(|t| *t < b).collect())
        }
        Range::Days(n) => ("day", days(today - chrono::Days::new(n.saturating_sub(1) as u64))),
        Range::All => {
            let from = local_date(first.clamp(EPOCH, now.max(EPOCH)));
            if (today - from).num_days() < 92 {
                return ("day", days(from));
            }
            let months = from.with_day(1).unwrap_or(from).iter_days().take_while(|d| *d <= today).filter(|d| d.day() == 1);
            ("month", months.map(day_start).collect())
        }
    }
}

/// Add up the requests of `range`, or of one session (`root:id`) over all time.
pub fn report(ix: &Index, range: Range, agent: Option<AgentKind>, session: Option<&str>, now: i64) -> Result<Report> {
    let (unit, starts) = bucket_starts(range, now, ix.first_usage()?.unwrap_or(now));
    let mut buckets: Vec<Bucket> = starts.iter().map(|&start| Bucket { start, sum: Sum::default() }).collect();
    let from = if range == Range::All { i64::MIN } else { starts.first().copied().unwrap_or(now) };
    let mut total = Sum::default();
    let mut agents: HashMap<AgentKind, Sum> = HashMap::new();
    let mut names: HashMap<(AgentKind, String), String> = HashMap::new();
    let mut models: HashMap<String, ModelSum> = HashMap::new();
    ix.each_usage(from, agent, session, |agent, e| {
        let name = names.entry((agent, e.model.clone())).or_insert_with(|| model_name(agent, &e.model)).as_str();
        let c = cost(e, name);
        total.add(e, c);
        agents.entry(agent).or_default().add(e, c);
        if !models.contains_key(name) {
            models.insert(name.to_string(), ModelSum { model: name.to_string(), agents: vec![], sum: Sum::default() });
        }
        if let Some(m) = models.get_mut(name) {
            m.sum.add(e, c);
            if !m.agents.contains(&agent) {
                m.agents.push(agent);
            }
        }
        // Anything before the first bucket is only in the totals.
        if let Some(i) = starts.partition_point(|s| *s <= e.ts).checked_sub(1) {
            buckets[i].sum.add(e, c);
        }
    })?;
    let mut models: Vec<ModelSum> = models.into_values().collect();
    for m in &mut models {
        m.agents.sort_unstable();
    }
    models.sort_unstable_by(|a, b| b.sum.tokens().cmp(&a.sum.tokens()).then_with(|| a.model.cmp(&b.model)));
    let mut agents: Vec<AgentSum> = agents.into_iter().map(|(agent, sum)| AgentSum { agent, name: agent.name(), sum }).collect();
    agents.sort_unstable_by(|a, b| b.sum.tokens().cmp(&a.sum.tokens()).then_with(|| a.agent.cmp(&b.agent)));
    Ok(Report { unit, total, buckets, models, agents })
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Sort {
    #[default]
    Newest,
    Tokens,
    Slowest,
}

/// Which requests to list.
#[derive(Debug, Clone, Default)]
pub struct RequestFilter {
    pub range: Option<Range>,
    pub agent: Option<AgentKind>,
    /// `root:id`
    pub session: Option<String>,
    /// As `model_name` gives it.
    pub model: Option<String>,
    pub sort: Sort,
    pub limit: usize,
    pub offset: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct Request {
    pub id: String,
    pub agent: AgentKind,
    /// The session's key, and its title while it's still listed.
    pub session: String,
    pub title: Option<String>,
    pub ts: i64,
    pub model: String,
    /// The name exactly as the session file has it.
    pub raw_model: String,
    pub effort: String,
    pub kind: String,
    /// The vendor's id for it.
    pub request: String,
    pub ms: Option<i64>,
    pub fast: u8,
    /// Same meaning as in `Sum`; `calls` is 1.
    #[serde(flatten)]
    pub sum: Sum,
    pub cache_write_1h: u64,
}

/// Single requests, and how many match in all.
pub fn requests(ix: &Index, f: &RequestFilter, now: i64) -> Result<(Vec<Request>, u64)> {
    let from = match f.range {
        None | Some(Range::All) => i64::MIN,
        Some(r) => bucket_starts(r, now, now).1.first().copied().unwrap_or(now),
    };
    // One model goes by several names (dates, efforts): list those in use.
    let names = match &f.model {
        Some(m) => Some(ix.usage_models()?.into_iter().filter(|(a, raw)| model_name(*a, raw) == *m).collect::<Vec<_>>()),
        None => None,
    };
    let (rows, total) = ix.usage_requests(from, f, names.as_deref())?;
    let list = rows.into_iter().map(|(agent, session, title, e)| {
        let model = model_name(agent, &e.model);
        let mut sum = Sum::default();
        sum.add(&e, cost(&e, &model));
        Request {
            id: hex::encode(e.id),
            agent,
            session,
            title: title.filter(|t| !t.is_empty()),
            ts: e.ts,
            model,
            raw_model: e.model,
            ms: (e.ms > 0).then_some(e.ms),
            fast: e.fast,
            sum,
            cache_write_1h: e.cache_write_1h,
            effort: e.effort,
            kind: e.kind,
            request: e.request,
        }
    });
    Ok((list.collect(), total))
}

/// "1.2M" style count.
pub fn human_count(n: u64) -> String {
    let (v, unit) = match n {
        0..=9_999 => return n.to_string(),
        10_000..=999_949 => (n as f64 / 1e3, "K"),
        999_950..=999_949_999 => (n as f64 / 1e6, "M"),
        _ => (n as f64 / 1e9, "B"),
    };
    format!("{v:.1}{unit}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn lines(v: &[Value]) -> Vec<u8> {
        v.iter().flat_map(|l| (l.to_string() + "\n").into_bytes()).collect()
    }
    fn events(agent: AgentKind, v: &[Value]) -> Vec<Event> {
        read(agent, &mut &lines(v)[..], 7).unwrap()
    }

    fn claude(id: &str, output: u64) -> Value {
        json!({"type":"assistant","timestamp":"2026-12-01T10:00:00Z","requestId":format!("req_{id}"),"message":{"id":id,"model":"claude-opus-5-6",
            "usage":{"input_tokens":10,"cache_read_input_tokens":1000,"cache_creation_input_tokens":300,"output_tokens":output,
                "cache_creation":{"ephemeral_1h_input_tokens":100,"ephemeral_5m_input_tokens":200},"output_tokens_details":{"thinking_tokens":5}}}})
    }

    #[test]
    fn claude_counts_a_streamed_message_once() {
        let ev = events(
            AgentKind::Claude,
            &[
                claude("m1", 1),
                claude("m1", 50),
                claude("m1", 50),
                claude("m2", 7),
                json!({"type":"assistant","message":{"id":"m3","model":"<synthetic>","usage":{"output_tokens":9}}}),
                json!({"type":"user","message":{"role":"user","content":"\"usage\""}}),
            ],
        );
        assert_eq!(ev.len(), 2);
        let e = &ev[0];
        assert_eq!((e.input, e.cache_read, e.cache_write, e.cache_write_1h, e.output, e.reasoning), (10, 1000, 300, 100, 50, 5));
        assert_eq!(e.ts, crate::transcript::parse_ts("2026-12-01T10:00:00Z"));
    }

    fn usage(input: u64, cached: u64, output: u64) -> Value {
        json!({"input_tokens":input,"cached_input_tokens":cached,"output_tokens":output,"reasoning_output_tokens":1,"total_tokens":input+output})
    }
    fn record(id: &str, u: Value) -> Value {
        json!({"timestamp":"2026-12-01T10:00:00Z","type":"token_usage_record","payload":{"response_id":id,"usage":u}})
    }
    fn count(total: Value, last: Value) -> Value {
        json!({"timestamp":"2026-12-01T10:00:01Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":total,"last_token_usage":last}}})
    }
    fn meta(id: &str, at: &str) -> Value {
        json!({"timestamp":at,"type":"session_meta","payload":{"id":id,"timestamp":at}})
    }
    fn model(m: &str) -> Value {
        json!({"timestamp":"2026-12-01T10:00:00Z","type":"turn_context","payload":{"model":m}})
    }

    #[test]
    fn codex_records_and_counts_are_one_request() {
        let ev = events(
            AgentKind::Codex,
            &[
                meta("a", "2026-12-01T10:00:00Z"),
                model("gpt-6.2-sol"),
                record("r1", usage(100, 60, 10)),
                count(usage(100, 60, 10), usage(100, 60, 10)),
                // Only the rate limits changed.
                count(usage(100, 60, 10), usage(100, 60, 10)),
                // Compaction: recorded, but never in the running count.
                record("r2", usage(500, 0, 20)),
                model("gpt-6.3-astra"),
                record("r3", usage(200, 100, 5)),
                count(usage(300, 160, 15), usage(200, 100, 5)),
            ],
        );
        let got: Vec<_> = ev.iter().map(|e| (e.model.as_str(), e.input, e.cache_read, e.output)).collect();
        assert_eq!(got, [("gpt-6.2-sol", 40, 60, 10), ("gpt-6.2-sol", 500, 0, 20), ("gpt-6.3-astra", 100, 100, 5)]);
    }

    #[test]
    fn how_long_requests_took() {
        let at = |s: &str| format!("2026-12-01T10:00:{s}Z");
        let answer = |id: &str, r: &str, s: &str| {
            let mut v = claude(id, 5);
            v["timestamp"] = json!(at(s));
            v["requestRef"] = json!(r);
            v["effort"] = json!("high");
            v["isSidechain"] = json!(true);
            v
        };
        let user = |s: &str| json!({"parentUuid":null,"type":"user","message":{"role":"user","content":"\"usage\""},"timestamp":at(s)});
        // Written with "type" first, which is how api-request lines are told apart.
        let sent = format!("{{\"type\":\"api-request\",\"id\":\"q2\",\"timestamp\":\"{}\"}}\n", at("20.500"));
        let mut file = lines(&[user("01"), answer("m1", "gone", "03"), answer("m1", "gone", "04"), user("10")]);
        file.extend(sent.as_bytes());
        file.extend(lines(&[answer("m2", "q2", "22")]));
        let ev = read(AgentKind::Claude, &mut &file[..], 7).unwrap();
        assert_eq!(ev.iter().map(|e| e.ms).collect::<Vec<_>>(), [3000, 1500]);
        assert_eq!((ev[0].effort.as_str(), ev[0].kind.as_str(), ev[0].request.as_str()), ("high", "subagent", "req_m1"));

        // Field order matters here too, so these are written out.
        let item = |s: &str, p: &str| format!("{{\"timestamp\":\"{}\",\"type\":\"response_item\",\"payload\":{p}}}\n", at(s));
        let mut file = lines(&[json!({"type":"session_meta","payload":{"id":"a","source":"exec"}}), json!({"type":"turn_context","payload":{"model":"gpt-5.5","effort":"low"}})]);
        let mut add = |b: Vec<u8>| file.extend(b);
        add(item("01", r#"{"type":"message","role":"user","content":[]}"#).into_bytes());
        add(item("03", r#"{"type":"reasoning"}"#).into_bytes());
        add(item("04", r#"{"type":"function_call"}"#).into_bytes());
        // Counted only after the tool ran: the answer itself ended at 04.
        add(item("30", r#"{"type":"function_call_output"}"#).into_bytes());
        let mut c = count(usage(100, 0, 10), usage(100, 0, 10));
        c["timestamp"] = json!(at("31"));
        add(lines(&[c]));
        add(item("33", r#"{"type":"message","role":"assistant","content":[]}"#).into_bytes());
        let mut r = record("r1", usage(50, 0, 5));
        r["timestamp"] = json!(at("34"));
        add(lines(&[r]));
        // A compaction, then an answer without anything new to read, in fast mode.
        let mut r = record("r2", usage(900, 0, 50));
        r["timestamp"] = json!(at("44"));
        let mut r3 = record("r3", usage(60, 0, 5));
        r3["timestamp"] = json!(at("49"));
        let tier = json!({"timestamp":at("45"),"type":"event_msg","payload":{"type":"thread_settings_applied","thread_settings":{"service_tier":"priority"}}});
        add(lines(&[r]));
        add(format!("{{\"timestamp\":\"{}\",\"type\":\"compacted\",\"payload\":{{\"message\":\"\",\"compaction_response_id\":\"r2\"}}}}\n", at("44")).into_bytes());
        add(lines(&[tier, r3]));
        let ev = read(AgentKind::Codex, &mut &file[..], 7).unwrap();
        assert_eq!(ev.iter().map(|e| e.ms).collect::<Vec<_>>(), [3000, 4000, 10_000, 5000]);
        assert_eq!((ev[2].kind.as_str(), ev[3].kind.as_str(), ev[2].fast, ev[3].fast), ("compact", "background", 0, 1));
        assert_eq!((ev[1].effort.as_str(), ev[1].kind.as_str(), ev[1].request.as_str()), ("low", "background", "r1"));
    }

    #[test]
    fn older_codex_forks_repeat_their_parent() {
        let parent = [
            meta("a", "2026-05-01T10:00:00Z"),
            model("gpt-5.5"),
            count(usage(100, 0, 10), usage(100, 0, 10)),
            count(usage(250, 0, 30), usage(150, 0, 20)),
        ];
        let mut fork = vec![meta("b", "2026-05-02T10:00:00Z")];
        fork.extend(parent.iter().cloned());
        fork.push(count(usage(400, 0, 35), json!(null)));
        let (p, f) = (events(AgentKind::Codex, &parent), events(AgentKind::Codex, &fork));
        assert_eq!((p.len(), f.len()), (2, 3));
        assert_eq!((p[0].id, p[1].id), (f[0].id, f[1].id));
        // Without `last_token_usage`, what the total grew by.
        assert_eq!((f[2].input, f[2].output), (150, 5));
        // Another conversation with the same counts is not a copy.
        let other = events(AgentKind::Codex, &[meta("c", "2026-05-03T10:00:00Z"), parent[1].clone(), parent[2].clone()]);
        assert_ne!(other[0].id, p[0].id);
    }

    #[test]
    fn agy_steps_and_compressed_files() {
        let v = [
            json!({"step_index":1,"source":"MODEL","type":"PLANNER_RESPONSE","created_at":"2026-12-01T10:00:00Z","model":"gemini-4-neon-high","input_tokens":700,"cache_read_tokens":300,"output_tokens":9}),
            json!({"step_index":2,"source":"MODEL","type":"PLANNER_RESPONSE","created_at":"2026-12-01T10:00:05Z","content":"no counts"}),
            json!({"step_index":3,"source":"SYSTEM","type":"CHECKPOINT","created_at":"2026-12-01T10:00:09Z","input_tokens":900,"output_tokens":40}),
        ];
        let ev = read(AgentKind::Agy, &mut &zstd::encode_all(&lines(&v)[..], 3).unwrap()[..], 0).unwrap();
        assert_eq!(ev.len(), 2);
        assert_eq!((ev[0].input, ev[0].cache_read, ev[0].output), (700, 300, 9));
        assert_eq!((ev[1].model.as_str(), ev[1].input, ev[1].output), ("gemini-4-neon-high", 900, 40));
    }

    #[test]
    fn names() {
        let agy = |m| model_name(AgentKind::Agy, m);
        assert_eq!(agy("gemini-4-neon-high"), "gemini-4-neon");
        assert_eq!(agy("gemini-4-hydrogen-tiered-high"), "gemini-4-hydrogen");
        assert_eq!(agy("gemini-helium-xhigh"), "gemini-helium");
        assert_eq!(model_name(AgentKind::Claude, "claude-opus-4-5-20251101"), "claude-opus-4-5");
        assert_eq!(model_name(AgentKind::Claude, "claude-opus-5-6[1m]"), "claude-opus-5-6");
        assert_eq!(model_name(AgentKind::Codex, "gpt-5.1-codex-max"), "gpt-5.1-codex-max");
    }

    #[test]
    fn prices() {
        let m = 1_000_000;
        let e = Event { input: m, cache_read: m, cache_write: 2 * m, cache_write_1h: m, output: m, ..Default::default() };
        // 4 + 0.2 + 5 + 8 + 20
        assert!((cost(&e, "claude-opus-5-6").unwrap() - 37.2).abs() < 1e-9);
        assert!((cost(&Event { fast: 1, ..e.clone() }, "claude-opus-5-6").unwrap() - 74.4).abs() < 1e-9);
        let gpt = |input| cost(&Event { input, output: 1000, ..Default::default() }, "gpt-6.2-sol").unwrap();
        assert!((gpt(272_000) - (0.544 + 0.01)).abs() < 1e-9);
        assert!((gpt(272_001) - (272_001.0 * 4.0 / 1e6 + 0.015)).abs() < 1e-9);
        assert!(cost(&e, "some-local-model").is_none());
        let fast = |model, fast, ts| speed_price(model, fast, ts);
        assert_eq!((fast("gpt-5.5", 1, 0), fast("gpt-6.2-sol", 2, 0), fast("gpt-6.2-sol", 2, i64::MAX), fast("gpt-5.4", 2, 0)), (Some(2.5), Some(3.0), Some(6.0), None));
    }

    #[test]
    fn reports_by_day_and_model() {
        let ix = Index::open_memory().unwrap();
        let noon = |d: u32| Local.with_ymd_and_hms(2026, 12, d, 12, 0, 0).unwrap().timestamp_millis();
        let ev = |n: u8, d, model: &str, input| Event { id: [n; 16], ts: noon(d), model: model.into(), input, output: 1, ..Default::default() };
        let old = Event { ts: noon(1) - 200 * 24 * HOUR, ..ev(9, 1, "gpt-5.5", 5) };
        ix.add_usage(AgentKind::Claude, "claude:s1", &[ev(1, 20, "claude-opus-5-6", 100), ev(2, 26, "claude-opus-5-6", 50), old]).unwrap();
        ix.add_usage(AgentKind::Agy, "agy-cli:s2", &[ev(3, 27, "claude-opus-5-6-high", 10), ev(4, 27, "mystery-high", 1)]).unwrap();
        // The same request from a copied session: counted once, with the larger numbers.
        ix.add_usage(AgentKind::Claude, "claude:copy", &[ev(1, 21, "claude-opus-5-6", 100), ev(2, 26, "claude-opus-5-6", 60)]).unwrap();

        let r = report(&ix, Range::Days(7), None, None, noon(27)).unwrap();
        assert_eq!((r.unit, r.buckets.len()), ("day", 7));
        assert_eq!((r.total.calls, r.total.input, r.total.unpriced_calls), (3, 71, 1));
        assert_eq!(r.buckets.iter().map(|b| b.sum.calls).collect::<Vec<_>>(), [0, 0, 0, 0, 0, 1, 2]);
        assert_eq!(r.models[0].model, "claude-opus-5-6");
        assert_eq!(r.models[0].agents, [AgentKind::Claude, AgentKind::Agy]);
        assert_eq!(r.models[1].model, "mystery");

        let r = report(&ix, Range::Days(8), Some(AgentKind::Claude), None, noon(27)).unwrap();
        assert_eq!((r.total.calls, r.total.input, r.buckets[0].sum.calls), (2, 160, 1));
        let r = report(&ix, Range::Today, None, None, noon(27)).unwrap();
        assert_eq!((r.unit, r.total.calls), ("hour", 2));
        assert_eq!(r.buckets.iter().map(|b| b.sum.calls).sum::<u64>(), 2);
        let r = report(&ix, Range::All, None, None, noon(27)).unwrap();
        assert_eq!((r.unit, r.total.calls), ("month", 5));
        assert_eq!(r.buckets.iter().map(|b| b.sum.calls).sum::<u64>(), 5);
        let r = report(&ix, Range::All, None, Some("claude:s1"), noon(27)).unwrap();
        assert_eq!(r.total.calls, 3);

        let list = |f: RequestFilter| {
            let (rows, total) = requests(&ix, &RequestFilter { limit: 10, ..f }, noon(27)).unwrap();
            (rows.iter().map(|r| r.sum.input).collect::<Vec<_>>(), total)
        };
        assert_eq!(list(RequestFilter { model: Some("claude-opus-5-6".into()), ..Default::default() }), (vec![10, 60, 100], 3));
        assert_eq!(list(RequestFilter { sort: Sort::Tokens, range: Some(Range::Days(7)), ..Default::default() }), (vec![60, 10, 1], 3));
        assert_eq!(list(RequestFilter { session: Some("claude:s1".into()), offset: 1, ..Default::default() }), (vec![100, 5], 3));
        assert_eq!(list(RequestFilter { model: Some("nothing".into()), ..Default::default() }), (vec![], 0));
    }

    #[test]
    fn ranges_and_counts() {
        assert_eq!(Range::parse("7d"), Some(Range::Days(7)));
        assert_eq!(Range::parse("today"), Some(Range::Today));
        assert_eq!(Range::parse("0"), None);
        assert_eq!(human_count(9_999), "9999");
        assert_eq!(human_count(12_340), "12.3K");
        assert_eq!(human_count(999_999), "1.0M");
        assert_eq!(human_count(3_934_515_964), "3.9B");
    }
}
