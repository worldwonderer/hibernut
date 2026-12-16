//! Turning raw session files into a readable conversation.
//!
//! Used for previews, full-text search, Markdown export and `read_session`
//! over MCP. Works on bytes, so it reads the same from disk or from a backup.

use crate::agents::{AgentKind, Meta};
use serde::Serialize;
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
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
            t.text = crate::util::clip(&t.text, TURN_CLIP);
        }
        if t.role == Role::Assistant {
            self.last_reply = crate::util::one_line(&t.text, 200);
        }
        let merges = self.turns.last().map(|l| l.role == t.role && t.role != Role::Tool).unwrap_or(false);
        if t.role == Role::User && !(merges && !self.truncated) {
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
        line.clear();
        match reader.by_ref().read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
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
        p.meta.first_user = crate::util::one_line(&u.text, 200);
    }
    p.meta.last_reply = p.last_reply.clone();
    if p.meta.title.is_empty() {
        p.meta.title = title_from_turns(&p.turns);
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
    Turn { role: Role::Tool, text: crate::util::clip(&text, TOOL_CLIP), ts: ts.to_string() }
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
        return crate::util::one_line(text, 40);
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
                return crate::util::one_line(&s, 160);
            }
        }
        return crate::util::one_line(&v.to_string(), 160);
    }
    match v {
        Value::String(s) => crate::util::one_line(s, 160),
        Value::Null => String::new(),
        o => crate::util::one_line(&o.to_string(), 160),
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
    if out.len() > cap {
        let mut end = cap;
        while !out.is_char_boundary(end) {
            end -= 1;
        }
        out.truncate(end);
    }
    out
}

/// Options for rendering a conversation for people or for an AI.
#[derive(Debug, Clone, Copy)]
pub struct RenderOpts {
    /// Include tool calls and outputs.
    pub tools: bool,
    /// Max characters per message (0 = unlimited).
    pub clip: usize,
}

/// Render turns as Markdown.
pub fn to_markdown(title: &str, turns: &[Turn], opts: RenderOpts) -> String {
    let mut out = format!("# {}\n\n", title);
    for (i, t) in turns.iter().enumerate() {
        if t.role == Role::Tool && !opts.tools {
            continue;
        }
        let who = match t.role {
            Role::User => crate::i18n::s("**你**", "**You**"),
            Role::Assistant => "**AI**",
            Role::Tool => crate::i18n::s("`工具`", "`Tool`"),
        };
        let body = if opts.clip > 0 { crate::util::clip(&t.text, opts.clip) } else { t.text.clone() };
        out.push_str(&format!("{who} · #{}\n\n{}\n\n", i + 1, body.trim()));
    }
    out
}

#[cfg(test)]
mod tests {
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
