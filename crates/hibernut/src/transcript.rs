//! Turning raw session files into a readable conversation.
//!
//! Used for previews, full-text search, Markdown export and `read_session`
//! over MCP. Works on bytes, so it reads the same from disk or from a backup.

use crate::agents::{AgentKind, Meta};
use crate::redact;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};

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
    /// Someone asking hibernut about past sessions, or its answer. Shown like
    /// any other call, but nothing to find: it only repeats other sessions.
    #[serde(skip)]
    pub echo: bool,
}

impl Turn {
    /// In the person's place, but written by their tool.
    pub fn automatic(&self) -> bool {
        self.role == Role::User && is_automatic(&self.text)
    }

    /// A message of the person's own. Each begins a turn.
    fn asks(&self) -> bool {
        self.role == Role::User && !self.automatic()
    }
}

/// Task notifications, summaries of what no longer fit, and reminders of
/// Codex. `notAsked` in app.js goes by the same.
fn is_automatic(text: &str) -> bool {
    let t = text.trim_start();
    ["<task-notification>", "This session is being continued from a previous conversation", "<codex_internal_context"].iter().any(|s| t.starts_with(s))
}

#[derive(Debug, Default)]
pub struct Parsed {
    pub turns: Vec<Turn>,
    pub meta: Meta,
    /// Stopped keeping turns after `budget` bytes (meta is still complete).
    pub truncated: bool,
    /// How many pictures a message has, by its place in `turns`.
    pub pictures: BTreeMap<usize, usize>,
    /// Messages of which only the beginning was kept, by their place in `turns`.
    pub cut: BTreeSet<usize>,
    /// The one picture to keep: of this message, this one (both counted from 0).
    want: Option<(usize, usize)>,
    /// That picture, in base64.
    picture: Option<String>,
    budget: usize,
    used: usize,
    /// Characters of messages that no longer fit.
    left_out: usize,
    user_turns: u32,
    last_reply: String,
    /// The title Claude Code gave the session itself.
    ai_title: String,
    /// Prompts typed while Claude Code was at work: their ids, and whether the
    /// last message is one.
    queued: HashSet<String>,
    after_queued: bool,
    /// Calls to hibernut whose result is still to come, by their id.
    asked: HashSet<String>,
    /// Antigravity gives results no id: for each call of the last reply, in
    /// order, whether it was one to hibernut.
    steps: VecDeque<bool>,
}

/// How much text to keep of a conversation.
pub const FULL_BUDGET: usize = 64 << 20;
/// One message gets no more than this part of it, so that a pasted log doesn't
/// take the room of all that follows.
const MESSAGE_SHARE: usize = 8;

impl Parsed {
    pub fn new(budget: usize) -> Parsed {
        Parsed { budget, ..Default::default() }
    }

    /// To look for picture `n` of a message (both counted from 0). Doesn't read
    /// on once it has it.
    pub fn for_picture(message: usize, n: usize) -> Parsed {
        Parsed { want: Some((message, n)), ..Parsed::new(FULL_BUDGET) }
    }

    pub fn has_picture(&self) -> bool {
        self.picture.is_some()
    }

    /// The one `for_picture` was after, in base64.
    pub fn picture(self) -> Option<String> {
        self.picture
    }

    /// Go on with the next file of the same conversation. `end`: only its lines
    /// before this `ordinal`.
    pub fn read<R: std::io::Read>(&mut self, agent: AgentKind, r: R, end: Option<u64>) {
        read_into(self, agent, r, end);
    }

    pub fn finish(mut self) -> Parsed {
        finish(&mut self);
        self
    }

    fn push(&mut self, mut t: Turn) {
        if t.text.trim().is_empty() {
            return;
        }
        let mut cut = t.role == Role::Tool && (t.text.ends_with('…') || t.text.contains(TOOL_GAP));
        let most = self.budget / MESSAGE_SHARE;
        if t.role != Role::Tool && t.text.len() > most {
            let whole = t.text.trim();
            let kept = redact::cut_at(whole, most);
            let left = whole[kept.len()..].chars().count();
            if left > 0 {
                cut = true;
                t.text = crate::t!("{}\n\n[… 这条消息太长，后面还有 {left} 个字符没有读入]", "{}\n\n[… This message is too long. Its last {left} characters weren't read.]", fenced(kept));
            }
        }
        if t.role == Role::Assistant {
            self.last_reply.clone_from(&t.text);
        }
        let merges = self.turns.last().is_some_and(|l| l.role == t.role && t.role != Role::Tool && l.automatic() == t.automatic());
        if t.asks() && (!merges || self.truncated) {
            self.user_turns += 1;
        }
        self.truncated |= self.used + t.text.len() > self.budget.max(1);
        if self.truncated {
            if t.role != Role::Tool {
                self.left_out += t.text.chars().count();
            }
            return;
        }
        self.after_queued = false;
        self.used += t.text.len() + 2;
        if merges {
            let last = self.turns.last_mut().unwrap();
            last.text.push_str("\n\n");
            last.text.push_str(&t.text);
        } else {
            self.turns.push(t);
        }
        if cut {
            self.cut.insert(self.turns.len() - 1);
        }
    }

    /// Pictures (base64) that belong to the message just pushed.
    fn add_pictures<'a>(&mut self, found: impl Iterator<Item = &'a str>) {
        if self.truncated || self.turns.is_empty() {
            return;
        }
        let message = self.turns.len() - 1;
        for data in found {
            let n = self.pictures.entry(message).or_default();
            if self.want == Some((message, *n)) {
                self.picture = Some(data.to_string());
            }
            *n += 1;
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
    let mut p = Parsed::new(budget);
    p.read(agent, r, None);
    p.finish()
}

fn read_into<R: std::io::Read>(p: &mut Parsed, agent: AgentKind, r: R, end: Option<u64>) {
    use std::io::{BufRead, BufReader, Read};
    let mut r = BufReader::with_capacity(1 << 20, r);
    let is_zst = r.fill_buf().map(|b| b.len() >= 4 && b[..4] == [0x28, 0xB5, 0x2F, 0xFD]).unwrap_or(false);
    let reader: Box<dyn BufRead> = if is_zst {
        match zstd::stream::Decoder::with_buffer(r) {
            Ok(mut d) => {
                let _ = d.window_log_max(31);
                Box::new(BufReader::with_capacity(1 << 20, d))
            }
            Err(_) => return,
        }
    } else {
        Box::new(r)
    };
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
        if end.is_some_and(|end| ordinal(&line).is_some_and(|n| n >= end)) {
            break;
        }
        if agent == AgentKind::Codex {
            if p.meta.started != 0 && codex_skippable(&line, p.truncated) {
                continue;
            }
            if codex_tool_output(p, &line) {
                continue;
            }
        }
        let Ok(v) = serde_json::from_slice::<Value>(&line) else { continue };
        match agent {
            AgentKind::Claude => claude_line(p, &v),
            AgentKind::Codex => codex_line(p, &v),
            AgentKind::Agy => agy_line(p, &v),
        }
        if p.picture.is_some() {
            break;
        }
    }
}

/// The number Codex gives a line. It goes on counting in the next file.
fn ordinal(line: &[u8]) -> Option<u64> {
    #[derive(Deserialize)]
    struct Line {
        ordinal: Option<u64>,
    }
    serde_json::from_slice::<Line>(line).ok()?.ordinal
}

fn finish(p: &mut Parsed) {
    p.meta.turns = p.user_turns;
    let users = || p.turns.iter().filter(|t| t.asks()).chain(p.turns.iter().filter(|t| t.automatic()));
    if let Some(u) = users().find(|t| !is_weak_title(t.text.trim())).or_else(|| users().next()) {
        p.meta.first_user = redact::headline(&u.text, 200);
    }
    p.meta.last_reply = redact::headline(&p.last_reply, 200);
    if p.meta.title.is_empty() {
        p.meta.title = std::mem::take(&mut p.ai_title);
    }
    if p.meta.title.is_empty() {
        p.meta.title = title_from_turns(&p.turns);
        p.meta.title_derived = true;
    }
    if let Some(last) = p.turns.last_mut().filter(|_| p.left_out > 0) {
        last.text = crate::t!("{}\n\n[… 对话太长，后面还有 {} 个字符没有读入]", "{}\n\n[… The conversation is too long. Its last {} characters weren't read.]", fenced(&last.text), p.left_out);
        p.cut.insert(p.turns.len() - 1);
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

/// Of what a tool put out, this many characters are kept from its start and
/// from its end, which is where errors stand.
const TOOL_HEAD: usize = 300;
const TOOL_TAIL: usize = 600;
const TOOL_GAP: &str = "\n[…]\n";

fn tool(text: String, ts: &str) -> Turn {
    Turn { role: Role::Tool, text: both_ends(&text), ts: ts.to_string(), echo: false }
}

/// What came back from a call.
fn result(out: &str, ts: &str) -> Turn {
    Turn { role: Role::Tool, text: arrow(out), ts: ts.to_string(), echo: false }
}

fn arrow(out: &str) -> String {
    format!("→ {}", both_ends(out)).trim_end().to_string()
}

fn both_ends(text: &str) -> String {
    let text = text.trim();
    let at = |n: usize| text.char_indices().nth(n).map(|(i, _)| i);
    if text.len() <= TOOL_HEAD + TOOL_TAIL || at(TOOL_HEAD + TOOL_TAIL).is_none() {
        return text.to_string();
    }
    let from = text.char_indices().nth_back(TOOL_TAIL - 1).map_or(0, |(i, _)| i);
    format!("{}{TOOL_GAP}{}", redact::cut_at(text, at(TOOL_HEAD).unwrap_or(0)).trim_end(), redact::cut_from(text, from).trim_start())
}

/// Is this call one to hibernut, over MCP or in a shell? `name` with the server
/// it belongs to, where that is kept apart.
fn asks_hibernut(name: &str, input: &Value) -> bool {
    name.contains("hibernut")
        || ["command", "cmd", "CommandLine"].iter().any(|k| match &input[*k] {
            Value::String(line) => shell_asks(line),
            Value::Array(words) => command_asks(&words.iter().map(|w| w.as_str().unwrap_or("").to_string()).collect::<Vec<_>>()),
            _ => false,
        })
}

/// Codex also calls tools from a script of its own:
/// `tools.mcp__hibernut__recall_sessions({…})`, `tools.exec_command({cmd: "…"})`.
fn script_asks(js: &str) -> bool {
    let calls = |rest: &str| {
        let (name, rest) = rest.split_at(rest.find(|c: char| !c.is_ascii_alphanumeric() && c != '_').unwrap_or(rest.len()));
        name.contains("hibernut__") && rest.trim_start().starts_with('(')
    };
    js.split("tools.").skip(1).any(calls)
        || js.match_indices("cmd").any(|(i, _)| {
            let Some(rest) = js[i + 3..].trim_start_matches(['"', '\'']).trim_start().strip_prefix(':') else { return false };
            let mut it = rest.trim_start().chars();
            let Some(quote) = it.next().filter(|c| matches!(c, '"' | '\'' | '`')) else { return false };
            let mut line = String::new();
            while let Some(c) = it.next().filter(|c| *c != quote) {
                match if c == '\\' { it.next() } else { Some(c) } {
                    Some('n') if c == '\\' => line.push('\n'),
                    c => line.extend(c),
                }
            }
            shell_asks(&line)
        })
}

/// Does a shell line run `hibernut recall`, `search` or `show`? Only naming
/// them, as in a commit message or a `grep`, isn't running them.
fn shell_asks(line: &str) -> bool {
    line.contains("hibernut") && shell_commands(line).iter().any(|c| command_asks(c))
}

fn command_asks(words: &[String]) -> bool {
    let mut words = words;
    let mut wrapped = false;
    let (program, args) = loop {
        let Some((first, rest)) = words.split_first() else { return false };
        // `if`, `sudo`, `timeout 30`, `NO_COLOR=1`: the program comes after.
        let wraps = matches!(first.as_str(), "if" | "then" | "else" | "while" | "do" | "!" | "{" | "sudo" | "env" | "time" | "timeout" | "nohup" | "exec" | "command");
        let sets = first.split_once('=').is_some_and(|(n, _)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'));
        let option = wrapped && first.starts_with(|c: char| c == '-' || c.is_ascii_digit());
        if !(wraps || sets || option) {
            break (first, rest);
        }
        wrapped |= wraps;
        words = rest;
    };
    let name = program.rsplit(['/', '\\']).next().unwrap_or("");
    match name.strip_suffix(".exe").unwrap_or(name) {
        "hibernut" => args.first().is_some_and(|a| matches!(a.as_str(), "recall" | "search" | "show")),
        "sh" | "bash" | "zsh" | "fish" | "cmd" | "powershell" | "pwsh" => {
            let flag = |a: &String| a.eq_ignore_ascii_case("-command") || a.eq_ignore_ascii_case("/c") || (a.starts_with('-') && !a.starts_with("--") && a.ends_with('c'));
            args.iter().position(flag).and_then(|i| args.get(i + 1)).is_some_and(|line| shell_asks(line))
        }
        _ => false,
    }
}

/// The commands of a shell line, each as its words without their quotes. Good
/// enough to tell what is run from what is only text.
fn shell_commands(line: &str) -> Vec<Vec<String>> {
    let mut all: Vec<Vec<String>> = vec![vec![]];
    let mut word: Option<String> = None;
    // Where each text that follows (`<<EOF`) ends.
    let mut texts: Vec<String> = vec![];
    let mut it = line.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\'' => word.get_or_insert_default().extend(it.by_ref().take_while(|c| *c != '\'')),
            '"' => {
                let w = word.get_or_insert_default();
                while let Some(c) = it.next().filter(|c| *c != '"') {
                    let escaped = c == '\\' && matches!(it.peek(), Some('"' | '\\' | '$' | '`'));
                    w.extend(if escaped { it.next() } else { Some(c) });
                }
            }
            // The backslashes of a Windows path stay.
            '\\' if it.peek().is_some_and(|c| c.is_alphanumeric()) => word.get_or_insert_default().push(c),
            '\\' => {
                if let Some(c) = it.next().filter(|c| *c != '\n') {
                    word.get_or_insert_default().push(c);
                }
            }
            '#' if word.is_none() => while it.next_if(|c| *c != '\n').is_some() {},
            '<' if it.next_if_eq(&'<').is_some() => {
                if it.next_if_eq(&'<').is_none() {
                    while it.next_if(|c| matches!(c, '-' | ' ')).is_some() {}
                    let mut end = String::new();
                    while let Some(c) = it.next_if(|c| !c.is_whitespace() && !matches!(c, ';' | '&' | '|' | '<' | '>' | ')')) {
                        end.extend(Some(c).filter(|c| !matches!(c, '"' | '\'' | '\\')));
                    }
                    texts.push(end);
                }
            }
            c if c.is_whitespace() || matches!(c, ';' | '&' | '|' | '(' | ')' | '`') => {
                all.last_mut().unwrap().extend(word.take());
                if c == '\n' || !c.is_whitespace() {
                    all.push(vec![]);
                }
                for end in texts.drain(..if c == '\n' { texts.len() } else { 0 }) {
                    while it.peek().is_some() && it.by_ref().take_while(|c| *c != '\n').collect::<String>().trim() != end {}
                }
            }
            c => word.get_or_insert_default().push(c),
        }
    }
    all.last_mut().unwrap().extend(word);
    all
}

/// A title made from what was said has at most this many characters: enough for
/// a wide window. Whoever shows it cuts it to the room there is.
pub const TITLE: usize = 120;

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
        return redact::headline(text, TITLE);
    }
    String::new()
}

/// User turns that are real but make poor titles.
fn is_weak_title(t: &str) -> bool {
    is_automatic(t)
        || t.starts_with("<")
        || t.starts_with("[external")
        || t.lines().all(|l| matches!(l, "" | "[图片]" | "[image]"))
        || t.chars().count() < 2
}

/// Stands for a picture wherever only text goes: search, export, MCP.
fn picture_mark() -> &'static str {
    crate::i18n::s("[图片]", "[image]")
}

/// The base64 of a picture in a Claude message. One that is only a link isn't fetched.
fn claude_picture(v: &Value) -> Option<&str> {
    let src = &v["source"];
    (v["type"] == "image" && src["type"] == "base64").then(|| src["data"].as_str()).flatten()
}

/// The same in a Codex message or tool output.
fn codex_picture(v: &Value) -> Option<&str> {
    if v["type"] != "input_image" {
        return None;
    }
    let (head, data) = v["image_url"].as_str()?.split_once(',')?;
    (head.starts_with("data:") && head.ends_with(";base64")).then_some(data)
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

/// A slash command as it was typed, if anything was typed after it that says
/// more than a setting: `/fix the login page`.
fn slash_command(t: &str) -> Option<String> {
    let between = |tag: &str| Some(t.split_once(&format!("<{tag}>"))?.1.rsplit_once(&format!("</{tag}>"))?.0.trim());
    let (name, args) = (between("command-name")?.trim_start_matches('/'), between("command-args")?);
    let setting = matches!(
        name,
        "model" | "effort" | "config" | "theme" | "color" | "fast" | "vim" | "permissions" | "add-dir" | "output-style" | "sandbox" | "plugin" | "mcp" | "rename" | "resume" | "export"
    );
    (t.trim_start().starts_with("<command-") && !setting && !args.is_empty()).then(|| format!("/{name} {args}"))
}

/// What a person typed into Claude Code, or `None` for what it wrote itself.
fn typed(t: &str) -> Option<String> {
    slash_command(t).or_else(|| (!is_noise(t)).then(|| t.to_string()))
}

/// A prompt typed while Claude Code was at work: its text and its id. Task
/// notifications come the same way.
fn queued_prompt(v: &Value) -> Option<(&Value, &str)> {
    let a = &v["attachment"];
    let ok = a["type"] == "queued_command" && a["commandMode"] == "prompt" && a["origin"]["kind"].as_str().is_none_or(|k| k == "human") && a["isMeta"] != true;
    ok.then(|| (&a["prompt"], a["source_uuid"].as_str().unwrap_or("")))
}

/// Has this prompt been read already? One typed while Claude Code was at work
/// may also come as an ordinary line.
fn is_doubled(p: &mut Parsed, content: &Value, id: &str, queued: bool) -> bool {
    if !id.is_empty() && if queued { !p.queued.insert(id.to_string()) } else { p.queued.contains(id) } {
        return true;
    }
    let texts: Vec<&str> = match content {
        Value::String(t) => vec![t],
        c => c.as_array().into_iter().flatten().filter_map(|x| if x["type"] == "image" { Some(picture_mark()) } else { x["text"].as_str() }).collect(),
    };
    let text = texts.join("\n\n");
    let last = p.turns.last().filter(|t| t.asks() && !text.trim().is_empty());
    p.after_queued != queued && last.and_then(|t| t.text.trim_end().strip_suffix(text.trim())).is_some_and(|before| before.is_empty() || before.ends_with("\n\n"))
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
        "ai-title" => p.ai_title = s(v, "aiTitle"),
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
        "user" | "attachment" => {
            if v.get("isMeta").and_then(|x| x.as_bool()).unwrap_or(false) {
                return;
            }
            let queued = ty == "attachment";
            let (content, id) = match queued_prompt(v) {
                Some(q) => q,
                None if queued => return,
                None => (&v["message"]["content"], v["uuid"].as_str().unwrap_or("")),
            };
            if is_doubled(p, content, id, queued) {
                return;
            }
            if let Some(t) = content.as_str() {
                if let Some(text) = typed(t) {
                    p.push(Turn { role: Role::User, text, ts, echo: false });
                }
            } else if let Some(items) = content.as_array() {
                for it in items {
                    match it["type"].as_str().unwrap_or("") {
                        "text" => {
                            if let Some(text) = typed(it["text"].as_str().unwrap_or("")) {
                                p.push(Turn { role: Role::User, text, ts: ts.clone(), echo: false });
                            }
                        }
                        "image" => {
                            p.push(Turn { role: Role::User, text: picture_mark().into(), ts: ts.clone(), echo: false });
                            p.add_pictures(claude_picture(it).into_iter());
                        }
                        "tool_result" => {
                            let body = match &it["content"] {
                                Value::String(s) => s.clone(),
                                Value::Array(a) => a
                                    .iter()
                                    .map(|x| x["text"].as_str().map(str::to_string).unwrap_or_else(|| {
                                        if x["type"] == "image" { picture_mark().into() } else { String::new() }
                                    }))
                                    .collect::<Vec<_>>()
                                    .join("\n"),
                                _ => String::new(),
                            };
                            let echo = p.asked.remove(it["tool_use_id"].as_str().unwrap_or(""));
                            p.push(Turn { echo, ..result(&body, &ts) });
                            p.add_pictures(it["content"].as_array().into_iter().flatten().filter_map(claude_picture));
                        }
                        _ => {}
                    }
                }
            }
            p.after_queued |= queued;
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
                            echo: false,
                        }),
                        "tool_use" => {
                            let name = it["name"].as_str().unwrap_or("tool");
                            let input = summarize_input(&it["input"]);
                            let echo = asks_hibernut(name, &it["input"]);
                            if echo {
                                p.asked.extend(it["id"].as_str().map(str::to_string));
                            }
                            p.push(Turn { echo, ..tool(crate::t!("调用 {name} {input}", "call {name} {input}"), &ts) });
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

/// A tool's output, of which only the start and the end are kept, read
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
        #[serde(default)]
        call_id: String,
    }
    /// The output, already clipped the way `codex_line` would, and how many
    /// pictures it has.
    struct Output(String, usize);
    impl Default for Output {
        fn default() -> Self {
            Output(arrow(&codex_output(&Value::Null)), 0)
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
                    Ok(Output(arrow(s), 0))
                }
                fn visit_bool<E>(self, b: bool) -> Result<Output, E> {
                    Ok(Output(arrow(&b.to_string()), 0))
                }
                fn visit_i64<E>(self, n: i64) -> Result<Output, E> {
                    Ok(Output(arrow(&n.to_string()), 0))
                }
                fn visit_u64<E>(self, n: u64) -> Result<Output, E> {
                    Ok(Output(arrow(&n.to_string()), 0))
                }
                fn visit_f64<E>(self, n: f64) -> Result<Output, E> {
                    Ok(Output(arrow(&Value::from(n).to_string()), 0))
                }
                fn visit_unit<E>(self) -> Result<Output, E> {
                    Ok(Output::default())
                }
                fn visit_none<E>(self) -> Result<Output, E> {
                    Ok(Output::default())
                }
                fn visit_seq<A: serde::de::SeqAccess<'de>>(self, a: A) -> Result<Output, A::Error> {
                    let v = ShortStrings.visit_seq(a)?;
                    let pictures = v.as_array().into_iter().flatten().filter(|x| codex_picture(x).is_some()).count();
                    Ok(Output(arrow(&codex_output(&v)), pictures))
                }
                fn visit_map<A: serde::de::MapAccess<'de>>(self, a: A) -> Result<Output, A::Error> {
                    let v = ShortStrings.visit_map(a)?;
                    Ok(Output(arrow(&codex_output(&v)), 0))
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
    let pictures = l.payload.output.1;
    if pictures > 0 && p.want.is_some_and(|(message, _)| message == p.turns.len()) {
        return false;
    }
    if p.meta.started == 0 && !l.timestamp.is_empty() {
        p.meta.started = parse_ts(&l.timestamp);
    }
    let echo = p.asked.remove(&l.payload.call_id);
    p.push(Turn { role: Role::Tool, text: l.payload.output.0, ts: l.timestamp.into_owned(), echo });
    // Only counted: the pictures themselves weren't kept.
    p.add_pictures(std::iter::repeat_n("", pictures));
    true
}

/// Builds a `Value` like serde_json does, but leaves out the middle of long
/// strings (screenshots are MBs of base64): `both_ends` cuts there anyway, and
/// also looks a bit further than what it keeps, so as not to cut a secret in
/// two. A char is at most 4 bytes.
struct ShortStrings;

const SHORT_HEAD: usize = (TOOL_HEAD + redact::LOOKAHEAD + 1) * 4;
const SHORT_TAIL: usize = TOOL_TAIL * 4 + redact::LOOKBACK + 4;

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
        if s.len() <= SHORT_HEAD + SHORT_TAIL {
            return Ok(Value::String(s.to_string()));
        }
        let (mut head, mut tail) = (SHORT_HEAD, s.len() - SHORT_TAIL);
        while !s.is_char_boundary(head) {
            head += 1;
        }
        while !s.is_char_boundary(tail) {
            tail -= 1;
        }
        Ok(Value::String(format!("{}{}", &s[..head], &s[tail..])))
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

/// The text of a tool's output in Codex, with a mark for each picture. JSON if
/// it is anything else.
fn codex_output(v: &Value) -> String {
    let text = |x: &Value| if x["type"] == "input_image" { Some(picture_mark().to_string()) } else { x["text"].as_str().map(str::to_string) };
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().map(text).collect::<Option<Vec<_>>>().filter(|t| !t.is_empty()).map_or_else(|| v.to_string(), |t| t.join("\n")),
        o => o.to_string(),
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
                let parts: &[Value] = pl["content"].as_array().map(Vec::as_slice).unwrap_or_default();
                let pictures = parts.iter().filter(|c| c["type"] == "input_image").count();
                // Codex puts a pair of tags around each picture.
                let tag = |t: &str| matches!(t, "<image>" | "</image>") || (t.starts_with("<image name=") && t.ends_with('>') && !t.contains('\n'));
                let body: Vec<&str> = parts.iter().filter_map(|c| c["text"].as_str()).filter(|t| pictures == 0 || !tag(t.trim())).collect();
                let mut body = body.join("\n");
                if pictures > 0 && body.trim().is_empty() {
                    body = vec![picture_mark(); pictures].join("\n");
                }
                match role {
                    // Sessions imported from another agent carry its tool calls as user text.
                    "user" | "assistant" if body.trim_start().starts_with("[external_agent_tool") => p.push(tool(body, &ts)),
                    "user" if !is_noise(&body) => {
                        p.push(Turn { role: Role::User, text: body, ts, echo: false });
                        p.add_pictures(parts.iter().filter_map(codex_picture));
                    }
                    "assistant" => p.push(Turn { role: Role::Assistant, text: body, ts, echo: false }),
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
                let echo = asks_hibernut(&format!("{}{name}", s(pl, "namespace")), &args)
                    || asks_hibernut("", &pl["action"])
                    || (name == "exec" && args.as_str().is_some_and(script_asks));
                if echo {
                    p.asked.extend(pl["call_id"].as_str().map(str::to_string));
                }
                p.push(Turn { echo, ..tool(crate::t!("调用 {name} {}", "call {name} {}", summarize_input(&args)), &ts) });
            }
            "function_call_output" | "custom_tool_call_output" => {
                let echo = p.asked.remove(pl["call_id"].as_str().unwrap_or(""));
                p.push(Turn { echo, ..result(&codex_output(&pl["output"]), &ts) });
                p.add_pictures(pl["output"].as_array().into_iter().flatten().filter_map(codex_picture));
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
        "USER_INPUT" => {
            p.steps.clear();
            p.push(Turn { role: Role::User, text: agy_request(&content).to_string(), ts, echo: false });
        }
        "PLANNER_RESPONSE" => {
            let m = s(v, "model");
            if !m.is_empty() {
                p.meta.model = m;
            }
            let calls = v["tool_calls"].as_array().map(Vec::as_slice).unwrap_or_default();
            p.steps = calls.iter().map(agy_asks).collect();
            p.push(Turn { role: Role::Assistant, text: content, ts: ts.clone(), echo: false });
            for call in calls {
                let name = call["name"].as_str().unwrap_or("tool");
                let args = agy_args(call);
                // Some answer with a call instead of a message.
                match args.get("result").filter(|_| name == "finish") {
                    Some(answer) => p.push(Turn { role: Role::Assistant, text: agy_answer(answer), ts: ts.clone(), echo: false }),
                    None => {
                        let input = summarize_input(&args);
                        p.push(Turn { echo: agy_asks(call), ..tool(crate::t!("调用 {name} {input}", "call {name} {input}"), &ts) });
                    }
                }
            }
        }
        // Notes to the model come in between.
        _ if s(v, "source") == "SYSTEM" => p.push(tool(content, &ts)),
        _ => {
            let echo = p.steps.pop_front().unwrap_or(false);
            p.push(Turn { echo, ..result(&content, &ts) });
        }
    }
}

/// What the person typed. Antigravity puts it between tags, with the time and
/// changed settings behind it.
fn agy_request(content: &str) -> &str {
    let typed = content.trim_start().strip_prefix("<USER_REQUEST>").and_then(|t| t.rsplit_once("</USER_REQUEST>"));
    typed.map_or(content, |(t, _)| t.trim())
}

/// The arguments of a call. Some versions of Antigravity write each as JSON
/// once more: `"\"hibernut\""`.
fn agy_args(call: &Value) -> Value {
    let plain = |v: &Value| v.as_str().filter(|t| t.starts_with('"')).and_then(|t| serde_json::from_str(t).ok()).unwrap_or_else(|| v.clone());
    call["args"].as_object().into_iter().flatten().map(|(k, v)| (k.clone(), plain(v))).collect()
}

fn agy_asks(call: &Value) -> bool {
    let args = agy_args(call);
    asks_hibernut(&format!("{} {}", s(&args, "ServerName"), s(call, "name")), &args)
}

/// An answer may be text or data.
fn agy_answer(v: &Value) -> String {
    match v {
        Value::String(t) => t.clone(),
        Value::Null => String::new(),
        v => format!("```json\n{v:#}\n```"),
    }
}

/// Compact one-line view of a tool call's input.
fn summarize_input(v: &Value) -> String {
    // Antigravity writes them with capitals.
    let pick = ["command", "cmd", "commandline", "file_path", "path", "absolutepath", "targetfile", "pattern", "query", "url", "description", "prompt", "directorypath", "searchpath"];
    if let Value::Object(map) = v {
        for k in pick {
            if let Some((_, x)) = map.iter().find(|(name, _)| name.eq_ignore_ascii_case(k)) {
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

/// Text used for full-text search: all that the person and the AI said.
pub fn search_text(turns: &[Turn]) -> String {
    turns.iter().filter(|t| t.role != Role::Tool).flat_map(|t| [t.text.as_str(), "\n"]).collect()
}

/// Which turn each message belongs to, counted from 1. A turn is one message
/// from the person and everything up to their next one, automatic messages
/// included; what comes before the first one counts as turn 1.
pub fn turn_numbers(messages: &[Turn]) -> Vec<usize> {
    let mut n = 0;
    messages
        .iter()
        .map(|m| {
            n += m.asks() as usize;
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
        let body = redact::for_output(&t.text, opts.hide);
        let mut body = body.trim();
        let mut left = 0;
        if opts.clip > 0 {
            if let Some((at, _)) = body.char_indices().nth(opts.clip) {
                let kept = redact::cut_at(body, at);
                left = body[kept.len()..].chars().count();
                body = kept;
            }
        }
        // Output with code or HTML in it, cut anywhere, goes into a block of its own.
        let fence = longest_fence(body);
        let mut body = if t.role == Role::Tool && (fence >= 3 || body.lines().any(|l| l.trim_start().starts_with('<'))) {
            format!("{0}\n{body}\n{0}", "`".repeat(fence.max(2) + 1))
        } else {
            fenced(body)
        };
        if left > 0 {
            body += &crate::t!("\n\n[… 后面还有 {left} 个字符没有显示]", "\n\n[… {left} more characters not shown]");
        }
        out.push_str(&format!("{} · #{}\n\n{body}\n\n", who(t), opts.first + i + 1));
    }
    out
}

/// Whose message it is, as a heading.
fn who(t: &Turn) -> &'static str {
    match t.role {
        Role::User if t.automatic() => crate::i18n::s("**自动消息**", "**Automatic**"),
        Role::User => crate::i18n::s("**你**", "**You**"),
        Role::Assistant => "**AI**",
        Role::Tool => crate::i18n::s("`工具`", "`Tool`"),
    }
}

/// How long the longest row of backticks or tildes is that starts a line.
fn longest_fence(text: &str) -> usize {
    let row = |l: &str| l.bytes().take_while(|c| *c == b'`').count().max(l.bytes().take_while(|c| *c == b'~').count());
    text.lines().map(|l| row(l.trim_start())).max().unwrap_or(0)
}

/// With the block of code closed that `text` ends in, if it ends in one: else
/// all that follows would be code too.
fn fenced(text: &str) -> String {
    match open_fence(text) {
        Some(fence) => format!("{}\n{fence}", text.trim_end()),
        None => text.to_string(),
    }
}

/// The line that closes the block of code `text` ends in.
fn open_fence(text: &str) -> Option<String> {
    let mut open: Option<(char, usize, usize)> = None;
    // Where the text of the list item starts we are in. A block in it ends with it.
    let mut item = 0;
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        let mut rest = line.trim_start();
        let mut at: usize = line[..line.len() - rest.len()].chars().map(|c| if c == '\t' { 4 } else { 1 }).sum();
        if at < item {
            (item, open) = (0, None);
        }
        while let Some(text) = rest.trim_start_matches(|c: char| c.is_ascii_digit()).strip_prefix(['-', '*', '+', '.', ')']).filter(|t| open.is_none() && t.starts_with([' ', '\t'])) {
            let text = text.trim_start();
            at += rest.len() - text.len();
            (item, rest) = (at, text);
        }
        let Some(c) = rest.chars().next().filter(|c| matches!(c, '`' | '~')) else { continue };
        let n = rest.chars().take_while(|x| *x == c).count();
        match open {
            Some((o, len, from)) if o == c && n >= len && rest[n..].trim().is_empty() && at <= from + 3 => open = None,
            None if n >= 3 && at < item + 4 && !(c == '`' && rest[n..].contains('`')) => open = Some((c, n, at)),
            _ => {}
        }
    }
    open.map(|(c, n, at)| " ".repeat(at) + &c.to_string().repeat(n))
}

impl Parsed {
    /// What an export of it doesn't have. `tools`: with the tool calls.
    pub fn missing(&self, tools: bool) -> Option<String> {
        let (calls, long): (Vec<usize>, Vec<usize>) = self.cut.iter().partition(|i| self.turns.get(**i).is_some_and(|t| t.role == Role::Tool));
        let mut says = vec![];
        if !long.is_empty() {
            let which = long.iter().map(|i| format!("#{}", i + 1)).collect::<Vec<_>>().join(crate::i18n::s("、", ", "));
            says.push(crate::t!("以下消息太长，只保留了开头：{which}。", "Too long, so only the beginning is here: {which}."));
        }
        if tools && !calls.is_empty() {
            says.push(crate::i18n::s("较长的工具调用和输出有删节。", "Long tool calls and outputs are shortened.").into());
        }
        if self.truncated {
            says.push(crate::i18n::s("会话太长，结尾部分没有包含在内。", "The conversation is too long; its end is not included.").into());
        }
        Some(says.join(crate::i18n::s("", " "))).filter(|s| !s.is_empty())
    }
}

/// `to_markdown` with a line about the conversation below its title.
pub fn with_note(md: String, note: Option<String>) -> String {
    match note {
        Some(n) => md.replacen("\n\n", &format!("\n\n{n}\n\n"), 1),
        None => md,
    }
}

/// A message the way it is searched: as it reads on the page, in lower case,
/// without Markdown's stars and backticks and with one space for any gap.
/// `trPlain` in app.js does the same with what is on the page.
pub fn plain(text: &str, role: Role) -> String {
    if role == Role::Tool {
        let t = text.strip_prefix("调用 ").or_else(|| text.strip_prefix("call ")).unwrap_or(text);
        return plain_words(t.strip_prefix("→ ").unwrap_or(t));
    }
    let mut out = String::with_capacity(text.len());
    for (i, part) in text.split("```").enumerate() {
        // The language after the backticks isn't shown.
        let code = part.split_once('\n').filter(|(lang, _)| i % 2 == 1 && lang.chars().all(|c| c.is_alphanumeric() || "_+-".contains(c)));
        add_plain(&mut out, code.map_or(part, |(_, code)| code));
    }
    out
}

/// The same for what someone types to look for: all of it counts.
pub fn plain_words(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    add_plain(&mut out, text);
    out
}

fn add_plain(out: &mut String, text: &str) {
    for c in text.chars().filter(|c| !matches!(c, '*' | '`' | '•')) {
        if !c.is_whitespace() {
            out.extend(c.to_lowercase());
        } else if !out.ends_with(' ') {
            out.push(' ');
        }
    }
}

/// Where `text` has `needle`, both `plain`: byte offsets that don't overlap.
pub fn find_all(text: &str, needle: &str) -> Vec<usize> {
    if needle.trim().is_empty() {
        return vec![];
    }
    text.match_indices(needle).map(|(at, _)| at).collect()
}

/// How long `brief` may get, and one message in it, in characters.
pub const BRIEF_MAX: usize = 16_000;
const BRIEF_MESSAGE_MAX: usize = 3_500;
/// A message goes in as long as each can have this much, or all of itself.
const BRIEF_MESSAGE_MIN: usize = 1_000;

/// What `brief` says about the conversation besides its messages.
pub struct BriefHead<'a> {
    pub title: &'a str,
    pub tool: &'a str,
    pub project: &'a str,
    pub last_active: &'a str,
    /// Says so if it starts where another session was forked.
    pub continues: Option<String>,
    /// The session's id if an AI can read the rest with `read_session`.
    pub read_with: Option<&'a str>,
}

pub struct Brief {
    pub text: String,
    /// Messages in it, those of the conversation, and how many were shortened.
    pub included: usize,
    pub total: usize,
    pub shortened: usize,
}

/// The conversation word for word but short, to go on with in another tool:
/// its first request and the latest messages that fit, always masked.
pub fn brief(head: &BriefHead, turns: &[Turn]) -> Brief {
    // Masked before anything is cut, or part of a secret could be left.
    let said: Vec<usize> = (0..turns.len()).filter(|&i| turns[i].role != Role::Tool).collect();
    let text = |i: usize| fenced(redact::for_output(&turns[i].text, true).trim());
    let label = |i: usize| format!("{} · #{}\n\n", who(&turns[i]), i + 1);
    let line = |t: &str, max| redact::one_line(&redact::for_output(t, true), max);
    let total = said.len();
    let around = |included: usize, shortened: usize| {
        let (tool, project, last) = (head.tool, line(head.project, 300), head.last_active);
        let mut top = format!("# {}\n\n", line(head.title, 200));
        top += &crate::t!(
            "这是从 {tool} 里一段较早的对话摘出来的原文，由 hibernut 复制。请只当作背景：以当前的要求为准，没有核实过的细节先核实再用。\n\n",
            "These are verbatim excerpts from an earlier {tool} conversation, copied by hibernut. Use them as background only: follow the current request, and check any detail before you rely on it.\n\n"
        );
        if !project.is_empty() {
            top += &crate::t!("- 项目：{project}\n", "- Project: {project}\n");
        }
        top += &crate::t!("- 最后更新：{last}\n", "- Last activity: {last}\n");
        if let Some(from) = &head.continues {
            top += &format!("- {}\n", line(from, 300));
        }
        top += &if included == total {
            crate::t!("- 消息：共 {total} 条，全部在内", "- Messages: all {total}")
        } else {
            crate::t!("- 消息：共 {total} 条，这里有 {included} 条（最早的一条提问和最近的消息）", "- Messages: {included} of {total} (the first request and the latest ones)")
        };
        if shortened > 0 {
            top += &crate::t!("，其中 {shortened} 条缩短了中间部分", ", {shortened} of them shortened in the middle");
        }
        top += crate::i18n::s("。不含工具调用。\n\n", ". Tool calls are left out.\n\n");
        let end = head.read_with.map(|id| {
            crate::t!("完整对话可以用 hibernut 的 read_session 工具读取，id：{id}\n", "The full conversation can be read with hibernut's read_session tool, id: {id}\n")
        });
        (top, end.unwrap_or_default())
    };
    let chars = |t: &str| t.chars().count();
    let mut room = {
        // With the largest numbers it can have, and as if some were left out.
        let (top, end) = around(total.saturating_sub(1), total);
        BRIEF_MAX.saturating_sub(chars(&top) + chars(&end))
    };

    // The first request, then the latest messages, for as long as they fit.
    let mut picked: Vec<(usize, String, usize)> = vec![];
    let first = said.iter().copied().find(|&i| turns[i].asks()).or_else(|| said.iter().copied().find(|&i| turns[i].role == Role::User));
    for i in first.into_iter().chain(said.iter().rev().copied().filter(|&i| Some(i) != first)) {
        let t = text(i);
        let len = chars(&t);
        // And the blank line after it.
        let own = chars(&label(i)) + 2;
        let least: usize = picked.iter().map(|p| p.2.min(BRIEF_MESSAGE_MIN)).sum();
        if least + len.min(BRIEF_MESSAGE_MIN) + own > room {
            break;
        }
        room -= own;
        picked.push((i, t, len));
    }
    // What short messages don't need goes to the long ones.
    let mut lens: Vec<usize> = picked.iter().map(|p| p.2.min(BRIEF_MESSAGE_MAX)).collect();
    lens.sort_unstable();
    let mut share = BRIEF_MESSAGE_MAX;
    for (k, len) in lens.iter().enumerate() {
        let each = room / (lens.len() - k);
        if *len > each {
            share = each;
            break;
        }
        room -= len;
    }

    picked.sort_unstable_by_key(|p| p.0);
    let mut shortened = 0;
    let mut body = String::new();
    for (i, t, len) in &picked {
        body.push_str(&label(*i));
        if *len > share {
            shortened += 1;
            body.push_str(&middle_out(t, share));
        } else {
            body.push_str(t);
        }
        body.push_str("\n\n");
    }
    let (top, end) = around(picked.len(), shortened);
    Brief { text: top + &body + &end, included: picked.len(), total, shortened }
}

/// The start and the end of a text (already masked), at most `max` characters
/// with the note between them. A block of code cut in two is closed and opened again.
fn middle_out(text: &str, max: usize) -> String {
    let note = crate::i18n::s("\n\n[… 中间部分已省略 …]\n\n", "\n\n[… middle left out …]\n\n");
    let at = |n: usize| text.char_indices().nth(n).map_or(text.len(), |(i, _)| i);
    let total = text.chars().count();
    let mut room = max.saturating_sub(note.chars().count());
    loop {
        let (start, end) = (room * 3 / 5, room - room * 3 / 5);
        let from = at(total.saturating_sub(end));
        let reopened = open_fence(&text[..from]).map(|f| f + "\n").unwrap_or_default();
        let short = format!("{}{note}{}", fenced(redact::cut_at(text, at(start)).trim_end()), fenced(&(reopened + text[from..].trim_start())));
        let over = short.chars().count().saturating_sub(max);
        if over == 0 || room == 0 {
            return short;
        }
        room = room.saturating_sub(over);
    }
}

#[cfg(test)]
mod tests {
    /// The start and the end of an output are kept, and reading it without a
    /// copy of all of it gives the same as the plain way.
    #[test]
    fn long_output_keeps_both_ends() {
        let long = format!("Compiling{}\nerror: could not compile `shop`", " step".repeat(4000));
        let kept = arrow(&long);
        assert!(kept.starts_with("→ Compiling step") && kept.ends_with("error: could not compile `shop`"), "{kept}");
        assert_eq!((kept.matches(TOOL_GAP).count(), kept.chars().count() <= 2 + TOOL_HEAD + TOOL_GAP.len() + TOOL_TAIL), (1, true));
        for whole in ["short", &"x".repeat(900), &"é".repeat(900)] {
            assert_eq!(arrow(whole), format!("→ {whole}"));
        }
        assert_eq!((arrow(""), arrow("  \n")), ("→".into(), "→".into()));
        // A secret on either cut is dropped, not cut in two.
        for at in 0..700 {
            let kept = arrow(&format!("{} AUTH_SECRET=0123456789abcdef0123456789abcdef {}", "a ".repeat(at), "b ".repeat(700 - at)));
            let masked = redact::mask(&kept);
            assert!(!masked.contains("abcdef") && !masked.contains("012345"), "{at}: {masked}");
        }

        let text = |t: &str| serde_json::json!({"type": "input_text", "text": t});
        let picture = serde_json::json!({"type": "input_image", "image_url": format!("data:image/png;base64,{}", "Q".repeat(100_000))});
        assert_eq!(codex_output(&serde_json::json!([text("hi"), picture, text("a \"b\"\nc")])), "hi\n[图片]\na \"b\"\nc");
        let secret = format!("{}DB_PASSWORD=hunter2horse{}", "é ".repeat(8000), "ü".repeat(590));
        for v in [
            serde_json::json!([text("hi"), picture]),
            serde_json::json!([text("Script failed"), text(&long), text(&long)]),
            serde_json::json!([text(&secret)]),
            serde_json::json!({"b": 1, "a": [true, null, "é"], "z": long}),
            serde_json::json!(["中".repeat(9000)]),
            serde_json::json!([text(&format!("hello{}world", " ".repeat(30_000)))]),
            serde_json::json!(secret),
            Value::Null,
            serde_json::json!(12.5),
        ] {
            // Through the line parser, which shortens strings while reading.
            let line = format!(r#"{{"timestamp":"2026-01-01T00:00:00Z","ordinal":7,"type":"response_item","payload":{{"type":"function_call_output","output":{v}}}}}"#);
            let mut p = Parsed { budget: usize::MAX, ..Default::default() };
            assert!(codex_tool_output(&mut p, line.as_bytes()));
            let mut slow = Parsed { budget: usize::MAX, ..Default::default() };
            codex_line(&mut slow, &serde_json::from_str(&line).unwrap());
            assert_eq!(p.turns[0].text, slow.turns[0].text);
            assert!(!p.turns[0].text.contains("horse"));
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
    fn claude_names_a_session_itself() {
        let title = |more: &[Value]| {
            let mut l = vec![serde_json::json!({"type": "user", "message": {"content": "https://example.com/a look"}})];
            l.extend_from_slice(more);
            let p = parse(AgentKind::Claude, lines(&l).as_bytes());
            (p.meta.title, p.meta.title_derived)
        };
        let ai = |t: &str| serde_json::json!({"type": "ai-title", "aiTitle": t});
        assert_eq!(title(&[ai("Page"), ai("Look at a page")]), ("Look at a page".into(), false));
        assert_eq!(title(&[serde_json::json!({"type": "custom-title", "customTitle": "Mine"}), ai("Page")]), ("Mine".into(), false));
        assert_eq!(title(&[ai("")]), ("https://example.com/a look".into(), true));
    }

    /// One line of Claude Code for a prompt typed while it was at work.
    fn queued(prompt: Value, id: &str, mode: &str, kind: Option<&str>) -> Value {
        let mut a = serde_json::json!({"type": "queued_command", "prompt": prompt, "commandMode": mode, "source_uuid": id});
        if let Some(kind) = kind {
            a["origin"] = serde_json::json!({"kind": kind});
        }
        serde_json::json!({"type": "attachment", "timestamp": "2026-12-01T10:00:00Z", "attachment": a})
    }

    #[test]
    fn prompts_typed_while_claude_works_are_messages() {
        let picture = |data: &str| serde_json::json!({"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": data}});
        let says = |t: &str| serde_json::json!({"type": "assistant", "message": {"content": [{"type": "text", "text": t}]}});
        let user = |t: &str, id: &str| serde_json::json!({"type": "user", "uuid": id, "message": {"content": t}});
        let data = lines(&[
            user("build it", "u1"),
            says("building"),
            queued("use the old colors".into(), "q1", "prompt", Some("human")),
            queued("<task-notification>done</task-notification>".into(), "q2", "task-notification", Some("task-notification")),
            // The same again as an ordinary line, at once or later.
            user("use the old colors", "u2"),
            says("sure"),
            user("use the old colors", "q1"),
            queued(serde_json::json!([{"type": "text", "text": "like here"}, picture("AAAA")]), "q3", "prompt", None),
            says("I see"),
            // Typed again on purpose.
            user("use the old colors", "u3"),
            serde_json::json!({"type": "attachment", "attachment": {"type": "file", "prompt": "no"}}),
        ]);
        let p = parse(AgentKind::Claude, data.as_bytes());
        let said: Vec<&str> = p.turns.iter().map(|t| t.text.as_str()).collect();
        assert_eq!(said, ["build it", "building", "use the old colors", "sure", "like here\n\n[图片]", "I see", "use the old colors"]);
        assert_eq!((p.meta.turns, p.turns[2].role, p.turns[2].ts.as_str()), (4, Role::User, "2026-12-01T10:00:00Z"));
        assert_eq!(p.pictures, BTreeMap::from([(4, 1)]));
        assert_eq!(find_picture(AgentKind::Claude, &[data.as_bytes()], 4, 0).as_deref(), Some("AAAA"));
        assert!(search_text(&p.turns).contains("like here"));
    }

    #[test]
    fn what_was_typed_after_a_slash_command_stays() {
        let command = |name: &str, args: &str| format!("<command-name>/{name}</command-name>\n            <command-message>{name}</command-message>\n            <command-args>{args}</command-args>");
        let said = |t: String| parse(AgentKind::Claude, serde_json::json!({"type": "user", "message": {"content": t}}).to_string().as_bytes()).turns.iter().map(|t| t.text.clone()).collect::<Vec<_>>();
        assert_eq!(said(command("fix", "the login page\nand its <b>")), ["/fix the login page\nand its <b>"]);
        assert_eq!(said("<command-message>shop:fix</command-message>\n<command-name>/shop:fix</command-name>\n<command-args>it</command-args>".into()), ["/shop:fix it"]);
        for (name, args) in [("model", "opus"), ("effort", "high"), ("fix", ""), ("compact", " ")] {
            assert!(said(command(name, args)).is_empty(), "{name}");
        }
        assert!(said("<command-message>fix</command-message>".into()).is_empty());
        assert_eq!(said("What does <command-args>x</command-args> after <command-name>y</command-name> do?".into()).len(), 1);
    }

    #[test]
    fn automatic_messages_are_marked_and_no_turns() {
        let user = |t: &str| serde_json::json!({"type": "user", "message": {"content": t}});
        let says = |t: &str| serde_json::json!({"type": "assistant", "message": {"content": [{"type": "text", "text": t}]}});
        let data = lines(&[
            user("This session is being continued from a previous conversation that ran out of context."),
            user("fix the cart"),
            says("on it"),
            user("<task-notification>\n<status>completed</status>\n</task-notification>"),
            says("tests pass"),
            user("<task-notification>two</task-notification>"),
            user("and the total"),
        ]);
        let p = parse(AgentKind::Claude, data.as_bytes());
        assert_eq!(p.turns.iter().map(Turn::automatic).collect::<Vec<_>>(), [true, false, false, true, false, true, false]);
        assert_eq!((p.meta.turns, p.meta.first_user.as_str(), p.meta.title.as_str()), (2, "fix the cart", "fix the cart"));
        assert_eq!(turn_numbers(&p.turns), [1, 1, 1, 1, 1, 1, 2]);
        let md = to_markdown("t", &p.turns, RenderOpts { tools: false, clip: 0, hide: true, first: 0 });
        assert!(md.contains("**自动消息** · #4\n\n<task-notification>") && md.contains("**你** · #7\n\nand the total") && md.matches("**你**").count() == 2, "{md}");
        let b = brief(&HEAD, &p.turns);
        assert!(b.text.contains("**自动消息** · #1\n\n") && b.text.contains("**你** · #2\n\nfix the cart"), "{}", b.text);

        let codex = lines(&[codex_says("user", serde_json::json!([{"type": "input_text", "text": "<codex_internal_context source=\"goal\">go on</codex_internal_context>"}])), codex_says("user", serde_json::json!([{"type": "input_text", "text": "sort the list"}]))]);
        let p = parse(AgentKind::Codex, codex.as_bytes());
        assert_eq!((p.turns.len(), p.turns[0].automatic(), p.meta.turns, p.meta.title.as_str()), (2, true, 1, "sort the list"));
        // The app leaves out the same ones from its list of questions.
        let js = include_str!("../ui/app.js");
        assert!(js.contains(r"/^\s*(?:<task-notification>|This session is being continued from a previous conversation|<codex_internal_context)/"));
    }

    #[test]
    fn long_messages_are_whole_or_say_what_is_missing() {
        let says = |t: String| serde_json::json!({"type": "USER_INPUT", "content": t});
        let long = format!("{}the last word", "word ".repeat(10_000));
        let p = parse(AgentKind::Agy, lines(&[says(long.clone())]).as_bytes());
        assert_eq!((p.turns[0].text.as_str(), p.cut.len()), (long.as_str(), 0));
        assert!(to_markdown("t", &p.turns, RenderOpts { tools: false, clip: 0, hide: true, first: 0 }).trim_end().ends_with("the last word"));

        // Over an eighth of what is kept in all: it says so, and what follows is still read.
        let answer = serde_json::json!({"type": "PLANNER_RESPONSE", "content": "noted"});
        let p = parse_reader(AgentKind::Agy, lines(&[says(format!("```\n{long}")), answer.clone()]).as_bytes(), 80_000);
        let kept = p.turns[0].text.split("\n```\n\n[… 这条消息太长，后面还有 ").collect::<Vec<_>>();
        let left: usize = kept[1].split(' ').next().unwrap().parse().unwrap();
        assert_eq!(kept[0].chars().count() + left, long.len() + 4, "{}", p.turns[0].text);
        assert_eq!((p.cut.iter().copied().collect::<Vec<_>>(), p.turns[1].text.as_str()), (vec![0], "noted"));

        // More than there is room for in all.
        let many: Vec<Value> = (0..20).flat_map(|_| [says("b ".repeat(500)), answer.clone()]).collect();
        let p = parse_reader(AgentKind::Agy, lines(&many).as_bytes(), 9_000);
        assert!(p.turns.last().unwrap().text.ends_with("个字符没有读入]") && p.truncated && p.cut.contains(&(p.turns.len() - 1)));
        assert_eq!(p.meta.turns, 20);

        // A long day's work of tools leaves the search all that was said.
        let work = (0..4000).flat_map(|i| [answer.clone(), serde_json::json!({"source": "MODEL", "type": "GENERIC", "content": format!("{i} {}", "x ".repeat(500))})]);
        let p = parse_reader(AgentKind::Agy, lines(&work.chain([says("the last question".into())]).collect::<Vec<_>>()).as_bytes(), FULL_BUDGET);
        assert!(!p.truncated && search_text(&p.turns).ends_with("the last question\n"));

        // Shortened only for showing.
        let md = to_markdown("t", &[turn(Role::User, "ab ".repeat(100))], RenderOpts { tools: false, clip: 30, hide: true, first: 0 });
        assert!(md.ends_with("[… 后面还有 269 个字符没有显示]\n\n"), "{md}");
    }

    #[test]
    fn antigravity_calls_have_a_name_and_answers_are_answers() {
        use serde_json::json;
        let plan = |content: &str, calls: Value| json!({"source": "MODEL", "type": "PLANNER_RESPONSE", "content": content, "tool_calls": calls});
        let step = |text: &str| json!({"source": "MODEL", "type": "GENERIC", "content": text});
        let data = lines(&[
            json!({"source": "USER_EXPLICIT", "type": "USER_INPUT", "content": "count them"}),
            plan("Looking", json!([
                {"name": "run_command", "args": {"CommandLine": "wc -l a.txt", "WaitMsBeforeAsync": 500, "toolSummary": "Counts"}},
                {"name": "read_file", "args": {"Path": "\"/w/b.txt\"", "StartLine": 1}},
                {"name": "update_focus", "args": {"focus": "counting"}}])),
            step("Command exited with code 0"),
            step("two lines"),
            step("ok"),
            plan("", json!([{"name": "finish", "args": {"result": "There are 12."}}])),
            step("Task is complete."),
            plan("", json!([{"name": "finish", "args": {"result": {"count": 12}}}])),
        ]);
        let p = parse(AgentKind::Agy, data.as_bytes());
        let said: Vec<&str> = p.turns.iter().map(|t| t.text.as_str()).collect();
        assert_eq!(
            said,
            [
                "count them",
                "Looking",
                "调用 run_command wc -l a.txt",
                "调用 read_file /w/b.txt",
                "调用 update_focus {\"focus\":\"counting\"}",
                "→ Command exited with code 0",
                "→ two lines",
                "→ ok",
                "There are 12.",
                "→ Task is complete.",
                "```json\n{\n  \"count\": 12\n}\n```"
            ]
        );
        assert_eq!((p.turns[8].role, p.meta.last_reply.contains("12")), (Role::Assistant, true));
    }

    /// Whatever is cut where: the next message isn't part of a block of code.
    #[test]
    fn a_cut_block_of_code_ends_with_its_message() {
        for (text, end) in [
            ("a\n```rust\nlet x;", Some("```")),
            ("a\n~~~~\n```\n~~~\nx", Some("~~~~")),
            ("```\na\n```\nb", None),
            ("```\na\n``` b\nc", Some("```")),
            ("Use ``` for code", None),
            ("```a``` b", None),
            ("    ```\nindented", None),
            ("- a\n  ```sh\n  ls", Some("  ```")),
            ("- ```sh\n  ls\n  ```\nb", None),
            ("1. a\n   - b\n     ```\n     x\n     ```\n   - c", None),
            // The list ends, and its block with it.
            ("- ```sh\n  ls\nback", None),
        ] {
            assert_eq!(open_fence(text).as_deref(), end, "{text:?}");
        }
        let opts = RenderOpts { tools: true, clip: 0, hide: true, first: 0 };
        let md = to_markdown("t", &[turn(Role::Assistant, "a\n```\nx"), turn(Role::Tool, "→ # Notes\n```sh\nls\n[…]\nend"), turn(Role::User, "next")], opts);
        assert!(md.contains("a\n```\nx\n```\n\n`工具`") && md.contains("#2\n\n````\n→ # Notes\n```sh\nls\n[…]\nend\n````\n\n**你**"), "{md}");
        assert!(to_markdown("t", &[turn(Role::Tool, "→ page\n<script src=\"a.js\">")], opts).ends_with("#1\n\n```\n→ page\n<script src=\"a.js\">\n```\n\n"));
        assert!(to_markdown("t", &[turn(Role::Tool, "→ a.txt")], opts).ends_with("#1\n\n→ a.txt\n\n"));

        let code = format!("Look:\n```rust\n{}```\nand that is all.", "let a = 1;\n".repeat(900));
        let short = middle_out(&code, 1000);
        assert!(short.contains("\n```\n\n[… 中间部分已省略 …]\n\n```\n") && short.ends_with("```\nand that is all."), "{short}");
        assert!(short.chars().count() <= 1000 && open_fence(&short).is_none());
        let b = brief(&HEAD, &[turn(Role::User, "look"), turn(Role::Assistant, "```\nx"), turn(Role::User, "next")]);
        assert!(b.text.contains("```\nx\n```\n\n**你** · #3"), "{}", b.text);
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
    fn running_hibernut_is_told_from_naming_it() {
        for line in [
            "hibernut recall 'why zstd'",
            "/usr/local/bin/hibernut search foo | head -5",
            r#"& "C:\Program Files\hibernut\hibernut.exe" recall foo"#,
            r"C:\tools\hibernut.exe show 1234",
            "cd /w/app && NO_COLOR=1 hibernut show 12345678 2>&1",
            "timeout 30 hibernut recall x",
            "for q in a b; do hibernut recall $q; done",
            "out=$(hibernut search x)",
            "bash -lc \"hibernut recall 'a b'\"",
            "ls # it's here\nhibernut recall x",
            "cat > a.txt <<'EOF'\nit's\nEOF\nhibernut recall x",
        ] {
            assert!(shell_asks(line), "{line}");
        }
        for line in [
            "git commit -m 'hibernut recall: rank better'",
            "echo \"then run; hibernut recall x\"",
            "grep -rn 'hibernut search' docs",
            "hibernut backup",
            "hibernut",
            "hibernut-desktop recall x",
            "ls recall # hibernut recall x",
            "cat > notes.md <<EOF\nhibernut recall x\nEOF\ncargo test",
            "cd hibernut && cargo test recall",
        ] {
            assert!(!shell_asks(line), "{line}");
        }
        assert!(script_asks(r#"const r = await tools.mcp__hibernut__recall_sessions({query: "x"}); text(r)"#));
        assert!(script_asks(r#"text(await tools.exec_command({cmd: "cd \"/w/a b\" && hibernut recall 'x'", workdir: "/w"}))"#));
        assert!(!script_asks(r#"text(await tools.exec_command({cmd: "rg 'hibernut recall' docs"}))"#));
        // Only named, in a patch or a search.
        assert!(!script_asks(r#"text(await tools.apply_patch("*** Update File: a.json\n+  \"allow\": [\"mcp__hibernut__recall_sessions\"]\n"))"#));
        assert!(!script_asks(r#"text(await tools.exec_command({cmd: "grep -rn mcp__hibernut__ src"}))"#));
    }

    /// Asking hibernut and its answers, over MCP and in a shell, among other
    /// calls: whose text is marked.
    #[test]
    fn calls_to_hibernut_are_marked_in_every_format() {
        let marked = |agent: AgentKind, lines: Vec<Value>| {
            let p = parse(agent, lines.iter().map(|l| format!("{l}\n")).collect::<String>().as_bytes());
            for t in &p.turns {
                assert!(!t.text.is_empty());
                assert_eq!(t.echo, t.text.contains("old news") || t.text.contains("hibernut"), "{t:?}");
            }
            assert_eq!(p.turns.iter().filter(|t| t.echo).count(), 4);
            p.turns.len()
        };
        use serde_json::json;
        let call = |id: &str, name: &str, input: Value| json!({"type": "tool_use", "id": id, "name": name, "input": input});
        let result = |id: &str, text: &str| json!({"type": "tool_result", "tool_use_id": id, "content": [{"type": "text", "text": text}]});
        // Two calls at once, answered in another order.
        let claude = vec![
            json!({"type": "user", "message": {"content": "look it up"}}),
            json!({"type": "assistant", "message": {"content": [call("a", "mcp__hibernut__recall_sessions", json!({"query": "x"})), call("b", "Bash", json!({"command": "ls"}))]}}),
            json!({"type": "user", "message": {"content": [result("b", "a.txt"), result("a", "old news")]}}),
            json!({"type": "assistant", "message": {"content": [call("c", "Bash", json!({"command": "hibernut recall x"}))]}}),
            json!({"type": "user", "message": {"content": [result("c", "old news")]}}),
        ];
        assert_eq!(marked(AgentKind::Claude, claude), 7);

        let item = |payload: Value| json!({"timestamp": "2026-01-01T00:00:00Z", "type": "response_item", "payload": payload});
        let call = |ty: &str, id: &str, more: Value| {
            let mut v = json!({"type": ty, "call_id": id});
            v.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            item(v)
        };
        let codex = vec![
            call("function_call", "a", json!({"name": "hibernut__recall_sessions", "arguments": "{\"query\":\"x\"}"})),
            call("function_call", "b", json!({"name": "shell", "arguments": "{\"command\":[\"bash\",\"-lc\",\"ls\"]}"})),
            call("function_call_output", "b", json!({"output": "a.txt"})),
            call("function_call_output", "a", json!({"output": [{"type": "input_text", "text": "old news"}]})),
            call("function_call", "c", json!({"name": "shell", "arguments": "{\"command\":[\"bash\",\"-lc\",\"hibernut recall x\"]}"})),
            // Not read by the shortcut for outputs.
            json!({"type": "response_item", "payload": {"type": "function_call_output", "call_id": "c", "output": "old news"}}),
        ];
        assert_eq!(marked(AgentKind::Codex, codex), 6);
        // Named without the server it belongs to, a command of its own kind, and a script.
        for ask in [
            json!({"type": "function_call", "call_id": "a", "namespace": "mcp__hibernut__", "name": "search_sessions", "arguments": "{}"}),
            json!({"type": "local_shell_call", "call_id": "a", "action": {"type": "exec", "command": ["hibernut", "show", "x"]}}),
            json!({"type": "custom_tool_call", "call_id": "a", "name": "exec", "input": "text(await tools.exec_command({cmd: 'hibernut recall x'}))"}),
        ] {
            let lines = [item(ask), item(json!({"type": "custom_tool_call_output", "call_id": "a", "output": "old"}))];
            let p = parse(AgentKind::Codex, lines.map(|l| format!("{l}\n")).concat().as_bytes());
            assert_eq!(p.turns.iter().map(|t| t.echo).collect::<Vec<_>>(), [true, true], "{:?}", p.turns);
        }

        let step = |ty: &str, text: &str| json!({"source": "MODEL", "type": ty, "content": text});
        let agy = vec![
            json!({"source": "USER_EXPLICIT", "type": "USER_INPUT", "content": "look it up"}),
            json!({"source": "MODEL", "type": "PLANNER_RESPONSE", "content": "ok", "tool_calls": [
                {"name": "run_command", "args": {"CommandLine": "\"ls\""}},
                {"name": "call_mcp_tool", "args": {"ServerName": "\"hibernut\"", "ToolName": "\"recall_sessions\""}},
                {"name": "run_command", "args": {"CommandLine": "\"hibernut recall x\""}}]}),
            step("RUN_COMMAND", "a.txt"),
            json!({"source": "SYSTEM", "type": "SYSTEM_MESSAGE", "content": "a note"}),
            step("MCP_TOOL", "old news"),
            step("RUN_COMMAND", "old news"),
            step("VIEW_FILE", "something else"),
        ];
        assert_eq!(marked(AgentKind::Agy, agy), 10);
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

    fn lines(v: &[Value]) -> String {
        v.iter().map(|l| format!("{l}\n")).collect()
    }

    /// A Codex line with these parts of a message, as Codex writes it.
    fn codex_says(role: &str, content: Value) -> Value {
        serde_json::json!({"timestamp": "2026-01-01T00:00:00Z", "type": "response_item", "payload": {"type": "message", "role": role, "content": content}})
    }

    fn find_picture(agent: AgentKind, files: &[&[u8]], message: usize, n: usize) -> Option<String> {
        let mut p = Parsed::for_picture(message, n);
        for f in files {
            p.read(agent, *f, None);
        }
        p.picture()
    }

    #[test]
    fn antigravity_messages_are_what_was_typed() {
        let says = |t: &str| serde_json::json!({"source": "USER_EXPLICIT", "type": "USER_INPUT", "created_at": "2026-12-31T09:52:58Z", "content": t}).to_string();
        let first = |t: &str| parse(AgentKind::Agy, says(t).as_bytes()).turns[0].text.clone();
        let meta = "\n<ADDITIONAL_METADATA>\nThe current local time is: 2026-12-31T01:52:58-08:00.\n</ADDITIONAL_METADATA>";
        assert_eq!(first(&format!("<USER_REQUEST>\nFix the login\nand its test\n</USER_REQUEST>{meta}")), "Fix the login\nand its test");
        assert_eq!(first(&format!("<USER_REQUEST>\nWhat is </USER_REQUEST> for?\n</USER_REQUEST>{meta}")), "What is </USER_REQUEST> for?");
        // Older versions, and a person who writes about the tag.
        for t in ["Fix the login", "Why is there <USER_REQUEST> in the log?", "<USER_REQUEST> without an end"] {
            assert_eq!(first(t), t);
        }
    }

    /// Messages are counted through all files of a thread, for pictures too.
    #[test]
    fn pictures_in_the_next_file_are_found() {
        let picture = |data: &str| serde_json::json!({"type": "input_image", "image_url": format!("data:image/png;base64,{data}")});
        let said = |t: &str| codex_says("assistant", serde_json::json!([{"type": "output_text", "text": t}]));
        let first = lines(&[codex_says("user", serde_json::json!([picture("AAAA")])), said("A window.")]);
        let next = lines(&[codex_says("user", serde_json::json!([picture("BBBB"), picture("CCCC")])), said("Two doors.")]);
        let files = [first.as_bytes(), next.as_bytes()];
        let mut p = Parsed::new(FULL_BUDGET);
        files.iter().for_each(|f| p.read(AgentKind::Codex, *f, None));
        assert_eq!(p.finish().pictures, BTreeMap::from([(0, 1), (2, 2)]));
        let get = |m, n| find_picture(AgentKind::Codex, &files, m, n);
        assert_eq!((get(0, 0).as_deref(), get(2, 1).as_deref(), get(2, 2)), (Some("AAAA"), Some("CCCC"), None));
    }

    #[test]
    fn claude_pictures_are_counted_and_found() {
        let picture = |data: &str| serde_json::json!({"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": data}});
        let link = serde_json::json!({"type": "image", "source": {"type": "url", "url": "https://example.com/a.png"}});
        let data = lines(&[
            serde_json::json!({"type": "user", "message": {"content": [{"type": "text", "text": "Look"}, picture("AAAA"), link, picture("BBBB")]}}),
            serde_json::json!({"type": "user", "message": {"content": [picture("CCCC")]}}),
            serde_json::json!({"type": "assistant", "message": {"content": [{"type": "tool_use", "name": "Read", "input": {"file_path": "a.png"}}]}}),
            serde_json::json!({"type": "user", "message": {"content": [{"type": "tool_result", "content": [{"type": "text", "text": "a.png"}, picture("DDDD")]}]}}),
        ]);
        let p = parse(AgentKind::Claude, data.as_bytes());
        // Two messages in a row are one here, and so are their pictures.
        assert_eq!(p.turns.len(), 3);
        assert_eq!(p.pictures, BTreeMap::from([(0, 3), (2, 1)]));
        assert!(p.turns.iter().all(|t| !t.text.contains("AAAA") && !t.text.contains("DDDD")));
        let get = |m, n| find_picture(AgentKind::Claude, &[data.as_bytes()], m, n);
        assert_eq!([get(0, 0), get(0, 1), get(0, 2), get(2, 0)].map(Option::unwrap), ["AAAA", "BBBB", "CCCC", "DDDD"]);
        assert_eq!((get(0, 3), get(1, 0), get(9, 0)), (None, None, None));
    }

    #[test]
    fn codex_pictures_leave_a_mark_and_are_found() {
        let picture = |data: &str| serde_json::json!({"type": "input_image", "image_url": format!("data:image/png;base64,{data}")});
        let text = |t: &str| serde_json::json!({"type": "input_text", "text": t});
        let output = serde_json::json!({"timestamp": "2026-01-01T00:00:00Z", "type": "response_item", "payload": {"type": "function_call_output", "output": [text("shot"), picture("CCCC"), picture("DDDD")]}});
        let data = lines(&[
            codex_says("user", serde_json::json!([picture("AAAA")])),
            codex_says("assistant", serde_json::json!([{"type": "output_text", "text": "A window."}])),
            codex_says("user", serde_json::json!([text("<image name=[Image #1]>"), picture("BBBB"), text("</image>"), text("[Image #1] and now?")])),
            output.clone(),
            codex_says("user", serde_json::json!([text("<image>"), text("is a tag")])),
        ]);
        let p = parse(AgentKind::Codex, data.as_bytes());
        let said: Vec<&str> = p.turns.iter().filter(|t| t.role != Role::Tool).map(|t| t.text.as_str()).collect();
        assert_eq!(said, ["[图片]", "A window.", "[Image #1] and now?", "<image>\nis a tag"]);
        assert_eq!(p.pictures, BTreeMap::from([(0, 1), (2, 1), (3, 2)]));
        // A picture says nothing as a title.
        assert_eq!(p.meta.title, "[Image #1] and now?");
        let get = |m, n| find_picture(AgentKind::Codex, &[data.as_bytes()], m, n);
        assert_eq!([get(0, 0), get(2, 0), get(3, 0), get(3, 1)].map(Option::unwrap), ["AAAA", "BBBB", "CCCC", "DDDD"]);
        assert_eq!(get(3, 2), None);
        // Read either way, a tool's output has the same pictures.
        let mut slow = Parsed { budget: usize::MAX, ..Default::default() };
        codex_line(&mut slow, &output);
        assert_eq!((&slow.turns[0].text, slow.pictures[&0]), (&p.turns[3].text, 2));
    }

    #[test]
    fn searched_the_way_it_reads() {
        assert_eq!(plain("Run `cargo test` **first**,\n\n- then  PUSH", Role::Assistant), "run cargo test first, - then push");
        assert_eq!(plain("See:\n```rust\nlet x = 1;\n```\ndone", Role::Assistant), "see: let x = 1; done");
        assert_eq!(plain("call Bash ls", Role::Tool), "bash ls");
        assert_eq!(plain("→ call it", Role::Tool), "call it");
        assert_eq!(find_all("aaaa", "aa"), [0, 2]);
        assert!(find_all("a b", " ").is_empty() && find_all("a", "").is_empty());
    }

    fn turn(role: Role, text: impl Into<String>) -> Turn {
        Turn { role, text: text.into(), ts: String::new(), echo: false }
    }

    const HEAD: BriefHead = BriefHead { title: "The shop", tool: "Codex", project: "/w/shop", last_active: "2026-12-01 10:00", continues: None, read_with: None };

    #[test]
    fn a_short_conversation_is_whole_in_a_brief() {
        let turns = [turn(Role::User, "Fix it"), turn(Role::Tool, "call Bash ls"), turn(Role::Assistant, "Done")];
        let b = brief(&BriefHead { read_with: Some("abc-123"), ..HEAD }, &turns);
        assert_eq!((b.included, b.total, b.shortened), (2, 2, 0));
        assert!(b.text.contains("消息：共 2 条，全部在内。") && !b.text.contains("缩短") && !b.text.contains("Bash"), "{}", b.text);
        assert!(b.text.contains("· #1\n\nFix it") && b.text.contains("· #3\n\nDone"), "{}", b.text);
        assert!(b.text.trim_end().ends_with("read_session 工具读取，id：abc-123"));
        assert!(!brief(&HEAD, &turns).text.contains("read_session"));
    }

    #[test]
    fn a_brief_keeps_within_its_limits() {
        let chars = |t: &str| t.chars().count();
        let long = |c: &str, k: usize| format!("START{k} {} END{k}", c.repeat(6000));
        // Many long ones, in a script of 3 bytes a character.
        let turns: Vec<Turn> = (0..60).map(|k| turn(if k % 2 == 0 { Role::User } else { Role::Assistant }, long("字", k))).collect();
        let b = brief(&HEAD, &turns);
        assert!(chars(&b.text) <= BRIEF_MAX && chars(&b.text) > BRIEF_MAX - 500, "{}", chars(&b.text));
        assert_eq!((b.total, b.shortened), (60, b.included));
        assert!(b.included >= 10, "{}", b.included);
        assert!(b.text.contains(&format!("共 60 条，这里有 {} 条", b.included)) && b.text.contains(&format!("其中 {} 条缩短", b.shortened)));
        // The first request, then the latest without a gap, each with both its ends.
        for k in std::iter::once(0).chain(60 - (b.included - 1)..60) {
            assert!(b.text.contains(&format!("START{k} ")) && b.text.contains(&format!(" END{k}\n")), "{k}");
        }
        assert!(!b.text.contains(&format!("START{} ", 60 - b.included)));

        // What the short ones leave goes to a long one, but not without end.
        let mut turns: Vec<Turn> = (0..4).map(|k| turn(Role::User, format!("short {k}"))).collect();
        turns.push(turn(Role::Assistant, long("x ", 9)));
        let b = brief(&HEAD, &turns);
        assert_eq!((b.included, b.shortened), (5, 1));
        let body = b.text.split("#5\n\n").nth(1).unwrap().trim_end();
        assert!((BRIEF_MESSAGE_MAX - 5..=BRIEF_MESSAGE_MAX).contains(&chars(body)), "{}", chars(body));
        assert!(brief(&HEAD, &[]).text.contains("共 0 条"));
    }

    /// A secret across a cut must not be left in part.
    #[test]
    fn a_brief_is_masked_before_it_is_cut() {
        let secret = "sk-ant-api03-SUPERSECRETKEY9876543210abcdefghijklmnop";
        for at in (0..4000).step_by(17) {
            let b = brief(&HEAD, &[turn(Role::User, format!("{} {secret} {}", "a ".repeat(at / 2), "b ".repeat(4000 - at / 2)))]);
            assert_eq!(b.shortened, 1);
            assert!(!b.text.contains("SECRET") && !b.text.contains("9876") && !b.text.contains("lmnop"), "{at}");
        }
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
