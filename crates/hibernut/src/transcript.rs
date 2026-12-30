//! Turning raw session files into a readable conversation.
//!
//! Used for previews, full-text search, Markdown export and `read_session`
//! over MCP. Works on bytes, so it reads the same from disk or from a backup.

use crate::agents::{AgentKind, Meta};
use crate::redact;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    User,
    Assistant,
    Tool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Turn {
    pub role: Role,
    pub text: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub ts: String,
}

#[derive(Debug, Default)]
pub struct Parsed {
    pub turns: Vec<Turn>,
    pub meta: Meta,
    /// Stopped keeping turns after `budget` bytes (meta is still complete).
    pub truncated: bool,
    budget: usize,
    used: usize,
    user_turns: u32,
    last_reply: String,
}

/// How much text to keep: enough for previews and search, or a full read.
pub const SUMMARY_BUDGET: usize = 2 << 20;
pub const FULL_BUDGET: usize = 64 << 20;
const TURN_CLIP: usize = 20_000;

impl Parsed {
    fn push(&mut self, mut t: Turn) {
        if t.text.trim().is_empty() {
            return;
        }
        if t.role != Role::Tool && t.text.len() > TURN_CLIP {
            t.text = redact::clip(&t.text, TURN_CLIP);
        }
        if t.role == Role::Assistant {
            self.last_reply.clone_from(&t.text);
        }
        let merges = self.turns.last().map(|l| l.role == t.role && t.role != Role::Tool).unwrap_or(false);
        if t.role == Role::User && (!merges || self.truncated) {
            self.user_turns += 1;
        }
        if self.truncated {
            return;
        }
        if self.used + t.text.len() > self.budget.max(1) {
            self.truncated = true;
            return;
        }
        self.used += t.text.len() + 2;
        if merges {
            let last = self.turns.last_mut().unwrap();
            last.text.push_str("\n\n");
            last.text.push_str(&t.text);
        } else {
            self.turns.push(t);
        }
    }
}

/// Parse a session's main file held in memory (tests, small files).
pub fn parse(agent: AgentKind, data: &[u8]) -> Parsed {
    parse_reader(agent, data, FULL_BUDGET)
}

/// Parse a session file from disk without loading it all into memory.
pub fn parse_file(agent: AgentKind, path: &std::path::Path, budget: usize) -> std::io::Result<Parsed> {
    Ok(parse_reader(agent, std::fs::File::open(path)?, budget))
}

/// Stream-parse JSON lines (zstd-compressed or not), keeping at most `budget`
/// bytes of conversation text while still reading all metadata.
pub fn parse_reader<R: std::io::Read>(agent: AgentKind, r: R, budget: usize) -> Parsed {
    use std::io::{BufRead, BufReader, Read};
    let mut r = BufReader::with_capacity(1 << 20, r);
    let is_zst = r.fill_buf().map(|b| b.len() >= 4 && b[..4] == [0x28, 0xB5, 0x2F, 0xFD]).unwrap_or(false);
    let reader: Box<dyn BufRead> = if is_zst {
        match zstd::stream::Decoder::with_buffer(r) {
            Ok(mut d) => {
                let _ = d.window_log_max(31);
                Box::new(BufReader::with_capacity(1 << 20, d))
            }
            Err(_) => return Parsed::default(),
        }
    } else {
        Box::new(r)
    };
    let mut p = Parsed { budget, ..Default::default() };
    let mut line = Vec::new();
    let mut reader = reader;
    loop {
        // A rare huge line (tool outputs can be tens of MB) shouldn't keep
        // its buffer for the rest of the file.
        if line.capacity() > 8 << 20 {
            line = Vec::new();
        }
        line.clear();
        match reader.by_ref().read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        if agent == AgentKind::Codex {
            if p.meta.started != 0 && codex_skippable(&line, p.truncated) {
                continue;
            }
            if codex_tool_output(&mut p, &line) {
                continue;
            }
        }
        let Ok(v) = serde_json::from_slice::<Value>(&line) else { continue };
        match agent {
            AgentKind::Claude => claude_line(&mut p, &v),
            AgentKind::Codex => codex_line(&mut p, &v),
            AgentKind::Agy => agy_line(&mut p, &v),
        }
    }
    finish(&mut p);
    p
}

fn finish(p: &mut Parsed) {
    p.meta.turns = p.user_turns;
    let users = || p.turns.iter().filter(|t| t.role == Role::User);
    if let Some(u) = users().find(|t| !is_weak_title(t.text.trim())).or_else(|| users().next()) {
        p.meta.first_user = redact::headline(&u.text, 200);
    }
    p.meta.last_reply = redact::headline(&p.last_reply, 200);
    if p.meta.title.is_empty() {
        p.meta.title = title_from_turns(&p.turns);
        p.meta.title_derived = true;
    }
}

/// Codex may store rollouts as .jsonl.zst.
pub fn maybe_decompress(data: &[u8]) -> std::borrow::Cow<'_, [u8]> {
    if data.len() >= 4 && data[..4] == [0x28, 0xB5, 0x2F, 0xFD] {
        if let Ok(v) = zstd::decode_all(data) {
            return std::borrow::Cow::Owned(v);
        }
    }
    std::borrow::Cow::Borrowed(data)
}

fn s(v: &Value, k: &str) -> String {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string()
}

const TOOL_CLIP: usize = 600;

fn tool(text: String, ts: &str) -> Turn {
    Turn { role: Role::Tool, text: redact::clip(&text, TOOL_CLIP), ts: ts.to_string() }
}

/// A title from the first thing the person actually asked.
fn title_from_turns(turns: &[Turn]) -> String {
    for t in turns.iter().filter(|t| t.role == Role::User) {
        let text = t.text.trim();
        if let Some(rest) = text.strip_prefix("<scheduled-task") {
            let name = rest.split("name=\"").nth(1).and_then(|r| r.split('"').next()).unwrap_or("");
            return if name.is_empty() {
                crate::i18n::s("定时任务", "Scheduled task").into()
            } else {
                crate::t!("定时任务：{name}", "Scheduled task: {name}")
            };
        }
        if is_weak_title(text) {
            continue;
        }
        return redact::headline(text, 40);
    }
    String::new()
}

/// User turns that are real but make poor titles.
fn is_weak_title(t: &str) -> bool {
    t.starts_with("<task-notification>")
        || t.starts_with("This session is being continued from a previous conversation")
        || t.starts_with("<")
        || t.starts_with("[external")
        || t.chars().count() < 2
}

/// Is this user text injected by the harness rather than typed by a person?
fn is_noise(t: &str) -> bool {
    let t = t.trim_start();
    t.starts_with("<command-")
        || t.starts_with("<local-command")
        || t.starts_with("<system-reminder>")
        || t.starts_with("<environment_context>")
        || t.starts_with("<user_instructions>")
        || t.starts_with("<permissions")
        || t.starts_with("<INSTRUCTIONS>")
        || t.starts_with("# AGENTS.md")
        || t.starts_with("Caveat: The messages below")
        || t.starts_with("<turn_aborted>")
        || t.starts_with("<user_shell_command>")
}

fn claude_line(p: &mut Parsed, v: &Value) {
    let ty = s(v, "type");
    let ts = s(v, "timestamp");
    if p.meta.project.is_empty() {
        let cwd = s(v, "cwd");
        if !cwd.is_empty() {
            p.meta.project = cwd;
        }
    }
    if p.meta.origin.is_empty() {
        p.meta.origin = s(v, "entrypoint");
    }
    if p.meta.started == 0 && !ts.is_empty() {
        p.meta.started = parse_ts(&ts);
    }
    match ty.as_str() {
        "custom-title" => p.meta.title = s(v, "customTitle"),
        "api-request" => {
            let a = s(v, "account");
            if !a.is_empty() {
                p.meta.account = a[..a.len().min(16)].to_string();
            }
        }
        "api-request-route" => {
            let prov = s(v, "provider");
            let cred = s(v, "credential");
            if !prov.is_empty() && prov != "unrecorded" && prov != "anthropic" {
                p.meta.provider = prov;
            } else if cred == "login" || cred == "api_key" {
                p.meta.provider = cred;
            }
        }
        "user" => {
            if v.get("isMeta").and_then(|x| x.as_bool()).unwrap_or(false) {
                return;
            }
            let content = &v["message"]["content"];
            if let Some(t) = content.as_str() {
                if !is_noise(t) {
                    p.push(Turn { role: Role::User, text: t.to_string(), ts });
                }
            } else if let Some(items) = content.as_array() {
                for it in items {
                    match it["type"].as_str().unwrap_or("") {
                        "text" => {
                            let t = it["text"].as_str().unwrap_or("");
                            if !is_noise(t) {
                                p.push(Turn { role: Role::User, text: t.to_string(), ts: ts.clone() });
                            }
                        }
                        "image" => p.push(Turn { role: Role::User, text: crate::i18n::s("[图片]", "[image]").into(), ts: ts.clone() }),
                        "tool_result" => {
                            let body = match &it["content"] {
                                Value::String(s) => s.clone(),
                                Value::Array(a) => a
                                    .iter()
                                    .map(|x| x["text"].as_str().map(str::to_string).unwrap_or_else(|| {
                                        if x["type"] == "image" { crate::i18n::s("[图片]", "[image]").into() } else { String::new() }
                                    }))
                                    .collect::<Vec<_>>()
                                    .join("\n"),
                                _ => String::new(),
                            };
                            p.push(tool(format!("→ {}", body), &ts));
                        }
                        _ => {}
                    }
                }
            }
        }
        "assistant" => {
            let m = s(&v["message"], "model");
            if !m.is_empty() && m != "<synthetic>" {
                p.meta.model = m;
            }
            if let Some(items) = v["message"]["content"].as_array() {
                for it in items {
                    match it["type"].as_str().unwrap_or("") {
                        "text" => p.push(Turn {
                            role: Role::Assistant,
                            text: it["text"].as_str().unwrap_or("").to_string(),
                            ts: ts.clone(),
                        }),
                        "tool_use" => {
                            let name = it["name"].as_str().unwrap_or("tool");
                            let input = summarize_input(&it["input"]);
                            p.push(tool(crate::t!("调用 {name} {input}", "call {name} {input}"), &ts));
                        }
                        _ => {}
                    }
                }
            }
        }
        _ => {}
    }
}

/// A rollout line `codex_line` would get nothing from, told from its start
/// alone (`{"timestamp":"…",["ordinal":N,]"type":"…","payload":{"type":"…"`) so the rest,
/// often a long tool output, isn't parsed. Only for once `started` is known:
/// these lines would add nothing else. Anything shaped differently is parsed.
fn codex_skippable(line: &[u8], truncated: bool) -> bool {
    let Some((ty, pt)) = codex_head(line) else { return false };
    match ty {
        b"session_meta" | b"turn_context" => false,
        b"response_item" => {
            let Some(pt) = pt else { return false };
            match pt {
                b"message" => false,
                // Tool turns only matter while there's still room for text.
                b"function_call" | b"custom_tool_call" | b"local_shell_call" | b"function_call_output" | b"custom_tool_call_output" => truncated,
                _ => true,
            }
        }
        _ => true,
    }
}

/// `type` and `payload.type` of a rollout line, read from its start only.
fn codex_head(line: &[u8]) -> Option<(&[u8], Option<&[u8]>)> {
    fn quoted<'a>(b: &'a [u8], prefix: &[u8]) -> Option<(&'a [u8], &'a [u8])> {
        let rest = b.strip_prefix(prefix)?;
        let end = rest.iter().position(|&c| c == b'"' || c == b'\\')?;
        (rest[end] == b'"').then(|| (&rest[..end], &rest[end + 1..]))
    }
    let (_, mut rest) = quoted(line, b"{\"timestamp\":\"")?;
    // Newer Codex writes `"ordinal":N` between the two.
    if let Some(r) = rest.strip_prefix(b",\"ordinal\":") {
        let digits = r.iter().take_while(|c| c.is_ascii_digit()).count();
        if digits == 0 {
            return None;
        }
        rest = &r[digits..];
    }
    let (ty, rest) = quoted(rest, b",\"type\":\"")?;
    Some((ty, quoted(rest, b",\"payload\":{\"type\":\"").map(|(pt, _)| pt)))
}

/// A tool's output, kept only as its first few hundred characters, read
/// without copying the whole (sometimes tens of MB) of it. Same result as
/// `codex_line`; returns false to leave anything unusual to it.
fn codex_tool_output(p: &mut Parsed, line: &[u8]) -> bool {
    use std::borrow::Cow;
    #[derive(serde::Deserialize)]
    struct Line<'a> {
        #[serde(borrow)]
        timestamp: Cow<'a, str>,
        payload: Payload,
    }
    #[derive(serde::Deserialize)]
    struct Payload {
        #[serde(default)]
        output: Output,
    }
    /// The output, already clipped the way `codex_line` would.
    struct Output(String);
    impl Default for Output {
        fn default() -> Self {
            Output(clip_arrow_json(&Value::Null))
        }
    }
    impl<'de> serde::Deserialize<'de> for Output {
        fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            struct V;
            impl<'de> serde::de::Visitor<'de> for V {
                type Value = Output;
                fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                    f.write_str("any JSON value")
                }
                fn visit_str<E>(self, s: &str) -> Result<Output, E> {
                    Ok(Output(clip_arrow(s)))
                }
                fn visit_bool<E>(self, b: bool) -> Result<Output, E> {
                    Ok(Output(clip_arrow_json(&Value::Bool(b))))
                }
                fn visit_i64<E>(self, n: i64) -> Result<Output, E> {
                    Ok(Output(clip_arrow_json(&Value::from(n))))
                }
                fn visit_u64<E>(self, n: u64) -> Result<Output, E> {
                    Ok(Output(clip_arrow_json(&Value::from(n))))
                }
                fn visit_f64<E>(self, n: f64) -> Result<Output, E> {
                    Ok(Output(clip_arrow_json(&serde_json::Number::from_f64(n).map_or(Value::Null, Value::Number))))
                }
                fn visit_unit<E>(self) -> Result<Output, E> {
                    Ok(Output::default())
                }
                fn visit_none<E>(self) -> Result<Output, E> {
                    Ok(Output::default())
                }
                fn visit_seq<A: serde::de::SeqAccess<'de>>(self, a: A) -> Result<Output, A::Error> {
                    let v = ShortStrings.visit_seq(a)?;
                    Ok(Output(clip_arrow_json(&v)))
                }
                fn visit_map<A: serde::de::MapAccess<'de>>(self, a: A) -> Result<Output, A::Error> {
                    let v = ShortStrings.visit_map(a)?;
                    Ok(Output(clip_arrow_json(&v)))
                }
            }
            d.deserialize_any(V)
        }
    }
    match codex_head(line) {
        Some((b"response_item", Some(b"function_call_output" | b"custom_tool_call_output"))) => {}
        _ => return false,
    }
    let Ok(l) = serde_json::from_slice::<Line>(line) else { return false };
    if p.meta.started == 0 && !l.timestamp.is_empty() {
        p.meta.started = parse_ts(&l.timestamp);
    }
    // Already clipped, so `tool` would leave it as is.
    p.push(Turn { role: Role::Tool, text: l.payload.output.0, ts: l.timestamp.into_owned() });
    true
}

/// Builds a `Value` like serde_json does, but keeps only the start of each
/// string: enough that serializing it starts with the same bytes as the
/// full value for as far as `clip_arrow_json` reads.
struct ShortStrings;

/// How much of a tool output decides what is kept: the clip looks a bit
/// further, so as not to cut a secret in two. A char is at most 4 bytes.
const TOOL_HEAD: usize = (TOOL_CLIP + redact::LOOKAHEAD + 1) * 4;
const SHORT_STRING_CHARS: usize = TOOL_HEAD + 16;

impl<'de> serde::de::DeserializeSeed<'de> for ShortStrings {
    type Value = Value;
    fn deserialize<D: serde::Deserializer<'de>>(self, d: D) -> Result<Value, D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> serde::de::Visitor<'de> for ShortStrings {
    type Value = Value;
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("any JSON value")
    }
    fn visit_str<E>(self, s: &str) -> Result<Value, E> {
        let end = s.char_indices().nth(SHORT_STRING_CHARS).map(|(i, _)| i).unwrap_or(s.len());
        Ok(Value::String(s[..end].to_string()))
    }
    fn visit_bool<E>(self, b: bool) -> Result<Value, E> {
        Ok(Value::Bool(b))
    }
    fn visit_i64<E>(self, n: i64) -> Result<Value, E> {
        Ok(Value::from(n))
    }
    fn visit_u64<E>(self, n: u64) -> Result<Value, E> {
        Ok(Value::from(n))
    }
    fn visit_f64<E>(self, n: f64) -> Result<Value, E> {
        Ok(serde_json::Number::from_f64(n).map_or(Value::Null, Value::Number))
    }
    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_none<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut a: A) -> Result<Value, A::Error> {
        let mut v = vec![];
        while let Some(x) = a.next_element_seed(ShortStrings)? {
            v.push(x);
        }
        Ok(Value::Array(v))
    }
    fn visit_map<A: serde::de::MapAccess<'de>>(self, mut a: A) -> Result<Value, A::Error> {
        let mut m = serde_json::Map::new();
        while let Some(k) = a.next_key::<String>()? {
            let v = a.next_value_seed(ShortStrings)?;
            m.insert(k, v);
        }
        Ok(Value::Object(m))
    }
}

/// `clip_arrow(&v.to_string())`, serializing only as much of `v` as is kept
/// (outputs with screenshots are tens of MB of base64).
fn clip_arrow_json(v: &Value) -> String {
    struct Head {
        buf: Vec<u8>,
        cap: usize,
        more: bool,
    }
    impl std::io::Write for Head {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            let room = self.cap - self.buf.len();
            if b.len() > room {
                self.buf.extend_from_slice(&b[..room]);
                self.more = true;
                return Err(std::io::Error::other("enough"));
            }
            self.buf.extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut h = Head { buf: vec![], cap: TOOL_HEAD, more: false };
    let _ = serde_json::to_writer(&mut h, v);
    if !h.more {
        return clip_arrow(&String::from_utf8_lossy(&h.buf));
    }
    // Cut short: more chars arrived than the clip reads, and the whole value
    // (compact JSON) ends in `]` or `}`, so the plain way's trim changes
    // nothing. Don't trim this prefix: it may end inside a run of spaces the
    // whole value goes on past.
    let text = match std::str::from_utf8(&h.buf) {
        Ok(t) => t,
        Err(e) => std::str::from_utf8(&h.buf[..e.valid_up_to()]).unwrap_or(""),
    };
    redact::clip_long(&format!("→ {text}"), TOOL_CLIP)
}

/// `tool(format!("→ {out}"), …).text` without building the whole string.
fn clip_arrow(out: &str) -> String {
    let body = out.trim_end();
    if body.is_empty() {
        return "→".into();
    }
    let mut s = String::from("→ ");
    s.extend(body.chars().take(TOOL_CLIP + redact::LOOKAHEAD));
    if s.chars().nth(TOOL_CLIP).is_some() {
        return redact::clip_long(&s, TOOL_CLIP);
    }
    s
}

fn codex_line(p: &mut Parsed, v: &Value) {
    let ty = s(v, "type");
    let ts = s(v, "timestamp");
    let pl = &v["payload"];
    if p.meta.started == 0 && !ts.is_empty() {
        p.meta.started = parse_ts(&ts);
    }
    match ty.as_str() {
        "session_meta" => {
            p.meta.project = s(pl, "cwd");
            p.meta.provider = s(pl, "model_provider");
            let acc = s(pl, "creator_account_id");
            if !acc.is_empty() {
                p.meta.account = blake3::hash(acc.as_bytes()).to_hex()[..16].to_string();
            }
            p.meta.origin = s(pl, "originator");
        }
        "turn_context" => {
            let m = s(pl, "model");
            if !m.is_empty() {
                p.meta.model = m;
            }
            if p.meta.project.is_empty() {
                p.meta.project = s(pl, "cwd");
            }
        }
        "response_item" => match pl["type"].as_str().unwrap_or("") {
            "message" => {
                let role = pl["role"].as_str().unwrap_or("");
                let body: Vec<String> = pl["content"]
                    .as_array()
                    .map(|a| a.iter().filter_map(|c| c["text"].as_str().map(str::to_string)).collect())
                    .unwrap_or_default();
                let body = body.join("\n");
                match role {
                    // Sessions imported from another agent carry its tool calls as user text.
                    "user" | "assistant" if body.trim_start().starts_with("[external_agent_tool") => p.push(tool(body, &ts)),
                    "user" if !is_noise(&body) => p.push(Turn { role: Role::User, text: body, ts }),
                    "assistant" => p.push(Turn { role: Role::Assistant, text: body, ts }),
                    _ => {}
                }
            }
            "function_call" | "custom_tool_call" | "local_shell_call" => {
                let name = pl["name"].as_str().unwrap_or("tool");
                let args = pl.get("arguments").or_else(|| pl.get("input")).cloned().unwrap_or(Value::Null);
                let args = match &args {
                    Value::String(s) => serde_json::from_str::<Value>(s).unwrap_or(Value::String(s.clone())),
                    a => a.clone(),
                };
                p.push(tool(crate::t!("调用 {name} {}", "call {name} {}", summarize_input(&args)), &ts));
            }
            "function_call_output" | "custom_tool_call_output" => {
                let out = match &pl["output"] {
                    Value::String(s) => s.clone(),
                    o => o.to_string(),
                };
                p.push(tool(format!("→ {out}"), &ts));
            }
            _ => {}
        },
        _ => {}
    }
}

fn agy_line(p: &mut Parsed, v: &Value) {
    let ts = s(v, "created_at");
    if p.meta.started == 0 && !ts.is_empty() {
        p.meta.started = parse_ts(&ts);
    }
    let content = match &v["content"] {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        o => o.to_string(),
    };
    match s(v, "type").as_str() {
        "USER_INPUT" => p.push(Turn { role: Role::User, text: content, ts }),
        "PLANNER_RESPONSE" => {
            let m = s(v, "model");
            if !m.is_empty() {
                p.meta.model = m;
            }
            p.push(Turn { role: Role::Assistant, text: content, ts });
        }
        _ if !content.is_empty() => p.push(tool(content, &ts)),
        _ => {}
    }
}

/// Compact one-line view of a tool call's input.
fn summarize_input(v: &Value) -> String {
    let pick = ["command", "cmd", "file_path", "path", "pattern", "query", "url", "description", "prompt"];
    if let Value::Object(map) = v {
        for k in pick {
            if let Some(x) = map.get(k) {
                let s = match x {
                    Value::String(s) => s.clone(),
                    Value::Array(a) => a.iter().filter_map(|y| y.as_str()).collect::<Vec<_>>().join(" "),
                    o => o.to_string(),
                };
                return redact::one_line(&s, 160);
            }
        }
        return redact::one_line(&v.to_string(), 160);
    }
    match v {
        Value::String(s) => redact::one_line(s, 160),
        Value::Null => String::new(),
        o => redact::one_line(&o.to_string(), 160),
    }
}

/// RFC 3339 → ms (best effort).
pub fn parse_ts(ts: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(ts).map(|d| d.timestamp_millis()).unwrap_or(0)
}

/// Text used for full-text search: the human-visible conversation, capped.
pub fn search_text(turns: &[Turn], cap: usize) -> String {
    let mut out = String::new();
    for t in turns.iter().filter(|t| t.role != Role::Tool) {
        if out.len() >= cap {
            break;
        }
        out.push_str(&t.text);
        out.push('\n');
    }
    let end = redact::cut_at(&out, cap).len();
    out.truncate(end);
    out
}

/// Which turn each message belongs to, counted from 1. A turn is one message
/// from the person and everything up to their next one; what comes before the
/// first one counts as turn 1.
pub fn turn_numbers(messages: &[Turn]) -> Vec<usize> {
    let mut n = 0;
    messages
        .iter()
        .map(|m| {
            n += (m.role == Role::User) as usize;
            n.max(1)
        })
        .collect()
}

/// Options for rendering a conversation for people or for an AI.
#[derive(Debug, Clone, Copy)]
pub struct RenderOpts {
    /// Include tool calls and outputs.
    pub tools: bool,
    /// Max characters per message (0 = unlimited).
    pub clip: usize,
    /// Mask secrets.
    pub hide: bool,
    /// Where these messages start in the whole conversation.
    pub first: usize,
}

/// Render messages as Markdown. They keep their number in the whole
/// conversation, also when tool calls are left out.
pub fn to_markdown(title: &str, turns: &[Turn], opts: RenderOpts) -> String {
    let mut out = format!("# {}\n\n", redact::for_output(title, opts.hide));
    for (i, t) in turns.iter().enumerate() {
        if t.role == Role::Tool && !opts.tools {
            continue;
        }
        let who = match t.role {
            Role::User => crate::i18n::s("**你**", "**You**"),
            Role::Assistant => "**AI**",
            Role::Tool => crate::i18n::s("`工具`", "`Tool`"),
        };
        let mut body = redact::for_output(&t.text, opts.hide);
        if opts.clip > 0 {
            body = redact::clip(&body, opts.clip);
        }
        out.push_str(&format!("{who} · #{}\n\n{}\n\n", opts.first + i + 1, body.trim()));
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn arrow_clips_match_the_plain_way() {
        let plain = |out: &str| tool(format!("→ {out}"), "").text;
        for out in ["", "  \n", "short", &"x".repeat(598), &"x".repeat(599), &"é".repeat(2000), &format!("{}   ", "y".repeat(700))] {
            assert_eq!(clip_arrow(out), plain(out), "{out:?}");
        }
        let big = serde_json::json!([{"type": "input_text", "text": "hi"}, {"type": "input_image", "image_url": format!("data:image/png;base64,{}", "Q".repeat(100_000))}]);
        let small = serde_json::json!({"b": 1, "a": [true, null, "é"]});
        let cjk = serde_json::json!(["中".repeat(3000)]);
        let spaces = serde_json::json!([{"type": "input_text", "text": format!("hello{}world", " ".repeat(3000))}]);
        for v in [big, small, cjk, spaces, Value::Null, serde_json::json!(12.5)] {
            assert_eq!(clip_arrow_json(&v), plain(&v.to_string()));
            // Through the line parser, which shortens strings while reading.
            let line = format!(r#"{{"timestamp":"2026-01-01T00:00:00Z","ordinal":7,"type":"response_item","payload":{{"type":"function_call_output","output":{v}}}}}"#);
            let mut p = Parsed { budget: usize::MAX, ..Default::default() };
            assert!(codex_tool_output(&mut p, line.as_bytes()));
            assert_eq!(p.turns[0].text, plain(&v.to_string()));
        }
    }

    #[test]
    fn codex_skip_only_what_adds_nothing() {
        let l = |ty: &str, pt: &str| format!(r#"{{"timestamp":"2026-01-01T00:00:00Z","ordinal":3,"type":"{ty}","payload":{{"type":"{pt}","x":1}}}}"#);
        assert!(codex_skippable(l("event_msg", "token_count").as_bytes(), false));
        assert!(codex_skippable(l("response_item", "reasoning").as_bytes(), false));
        assert!(!codex_skippable(l("response_item", "message").as_bytes(), true));
        assert!(!codex_skippable(l("session_meta", "").as_bytes(), true));
        assert!(!codex_skippable(l("turn_context", "").as_bytes(), true));
        assert!(!codex_skippable(l("response_item", "custom_tool_call_output").as_bytes(), false));
        assert!(codex_skippable(l("response_item", "custom_tool_call_output").as_bytes(), true));
        // Other shapes are always parsed.
        assert!(!codex_skippable(br#"{"type":"event_msg","timestamp":"x"}"#, true));
        assert!(!codex_skippable(br#"{"timestamp":"a\"b","type":"event_msg"}"#, true));
        // Skipping changes nothing in what a real-looking rollout yields.
        let mut big = String::new();
        big.push_str(&format!("{}\n", r#"{"timestamp":"2026-01-01T00:00:00Z","type":"session_meta","payload":{"cwd":"/w/app"}}"#));
        for i in 0..50 {
            big.push_str(&format!("{}\n", l("event_msg", "token_count")));
            big.push_str(&format!(r#"{{"timestamp":"2026-01-01T00:00:01Z","type":"response_item","payload":{{"type":"message","role":"user","content":[{{"type":"input_text","text":"ask {i}"}}]}}}}"#));
            big.push('\n');
            big.push_str(&format!(r#"{{"timestamp":"2026-01-01T00:00:02Z","type":"response_item","payload":{{"type":"custom_tool_call_output","output":"{}"}}}}"#, "o".repeat(5000)));
            big.push('\n');
        }
        let p = parse_reader(AgentKind::Codex, big.as_bytes(), 10_000);
        assert!(p.truncated);
        assert_eq!(p.meta.turns, 50);
        assert_eq!(p.meta.project, "/w/app");
    }

    use super::*;

    #[test]
    fn claude_basic() {
        let data = r#"{"type":"user","cwd":"/w/app","timestamp":"2026-01-01T00:00:00Z","message":{"role":"user","content":"修一下登录"}}
{"type":"assistant","message":{"model":"claude-opus-5-5","content":[{"type":"text","text":"好的"},{"type":"tool_use","name":"Bash","input":{"command":"ls"}}]}}
{"type":"user","message":{"content":[{"type":"tool_result","content":"a.txt"}]}}
{"type":"custom-title","customTitle":"登录修复"}
{"type":"user","isMeta":true,"message":{"content":"meta"}}"#;
        let p = parse(AgentKind::Claude, data.as_bytes());
        assert_eq!(p.meta.title, "登录修复");
        assert_eq!(p.meta.project, "/w/app");
        assert_eq!(p.meta.model, "claude-opus-5-5");
        assert_eq!(p.meta.turns, 1);
        assert_eq!(p.turns.len(), 4);
        assert!(p.turns[2].text.contains("Bash ls"));
    }

    #[test]
    fn codex_basic() {
        let data = r#"{"timestamp":"2026-01-01T00:00:00Z","type":"session_meta","payload":{"id":"x","cwd":"/w/cli","model_provider":"openai","creator_account_id":"acc"}}
{"type":"turn_context","payload":{"model":"gpt-5.5-codex","cwd":"/w/cli"}}
{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"<environment_context>x</environment_context>"}]}}
{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"路径被截断"}]}}
{"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"已修复"}]}}"#;
        let p = parse(AgentKind::Codex, data.as_bytes());
        assert_eq!(p.meta.model, "gpt-5.5-codex");
        assert_eq!(p.meta.title, "路径被截断");
        assert_eq!(p.meta.turns, 1);
        assert_eq!(p.meta.account.len(), 16);
    }

    #[test]
    fn weak_titles() {
        crate::i18n::set("zh");
        let data = r#"{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"This session is being continued from a previous conversation that ran out of context."}]}}
{"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"ok"}]}}
{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"清理磁盘"}]}}"#;
        assert_eq!(parse(AgentKind::Codex, data.as_bytes()).meta.title, "清理磁盘");
        let data = r#"{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"<scheduled-task name=\"geo-daily\" file=\"x\">run</scheduled-task>"}]}}"#;
        assert_eq!(parse(AgentKind::Codex, data.as_bytes()).meta.title, "定时任务：geo-daily");
    }

    #[test]
    fn codex_zst() {
        let raw = br#"{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"hi"}]}}"#;
        let z = zstd::encode_all(&raw[..], 3).unwrap();
        let p = parse(AgentKind::Codex, &z);
        assert_eq!(p.meta.turns, 1);
    }

    #[test]
    fn agy_basic() {
        let data = r#"{"type":"USER_INPUT","source":"USER_EXPLICIT","content":"写发布说明","created_at":"2026-01-01T00:00:00Z"}
{"type":"PLANNER_RESPONSE","source":"MODEL","model":"gemini-4","content":"好的"}"#;
        let p = parse(AgentKind::Agy, data.as_bytes());
        assert_eq!(p.meta.model, "gemini-4");
        assert_eq!(p.turns.len(), 2);
    }
}
