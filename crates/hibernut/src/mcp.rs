//! MCP server (stdio, JSON-RPC 2.0) so an AI assistant can search and read
//! your past sessions. Reading is direct; anything that changes files
//! (restore, archive) becomes a request you approve in hibernut first.

use crate::agents::{self, AgentKind};
use crate::crypto::KeyError;
use crate::engine::{no_progress, ArchiveSelect, Engine, RestoreOpts};
use crate::i18n::{self, s};
use crate::index::{Filter, State};
use crate::memory::RecallHit;
use crate::transcript::{to_markdown, RenderOpts, Role};
use crate::util::{days_ms, human_bytes, now_ms};
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::io::{BufRead, Write};

const PROTOCOL: &str = "2025-06-18";

pub fn serve() -> Result<()> {
    let mut engine = Engine::open()?;
    let stdin = std::io::stdin();
    let mut out = std::io::stdout();
    let mut scanned_at = 0i64;
    for line in stdin.lock().split(b'\n') {
        // Bytes, not text: a line that isn't UTF-8 gets an error, it doesn't end the server.
        let line = line?;
        if line.trim_ascii().is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_slice(&line) {
            Ok(v) => v,
            Err(e) => {
                write_msg(&mut out, &json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":e.to_string()}}))?;
                continue;
            }
        };
        if !msg.is_object() {
            write_msg(&mut out, &json!({"jsonrpc":"2.0","id":null,"error":{"code":-32600,"message":"Invalid Request"}}))?;
            continue;
        }
        let id = msg.get("id").cloned();
        let method = msg["method"].as_str().unwrap_or("");
        let params = msg.get("params").cloned().unwrap_or(json!({}));
        let Some(id) = id else { continue }; // notification
        // Follow changes made in hibernut while we're running.
        let _ = engine.reload();
        i18n::set(&engine.cfg.language);
        let result: Result<Value> = match method {
            "initialize" => Ok(json!({
                "protocolVersion": params["protocolVersion"].as_str().unwrap_or(PROTOCOL),
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "hibernut", "version": env!("CARGO_PKG_VERSION")},
                "instructions": s(
                    "hibernut 保存并索引了用户过去的 AI 编程会话（Claude Code、Codex、Antigravity，包括活跃与已归档会话）。\
                     优先使用 recall_memory 搜索历史对话中的技术决策、报错修复和代码改动背景（支持中英文与代码混合检索，返回脱敏对话片段、相邻上下文与完整出处）；\
                     需要阅读完整对话上下文时，再用返回的 session_id 与消息编号（messages）调用 read_session，或用 search_sessions 浏览会话列表。\
                     restore_session 和 archive_sessions 只会发起请求，需要用户在 hibernut 里确认。",
                    "hibernut backs up and indexes the user's past AI coding sessions (Claude Code, Codex, Antigravity, including archived sessions). \
                     Use recall_memory first as the primary way to recall why past architectural decisions were made or how past errors/bugs were fixed — it returns secret-masked verbatim passages, neighbor context, and full provenance across Chinese, English, and code. \
                     Follow up with read_session using the returned session_id and message numbers for fuller context, or search_sessions to list sessions. \
                     restore_session and archive_sessions only create requests that the user must approve in hibernut."
                )
            })),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({"tools": tools()})),
            "tools/call" => {
                if !engine.cfg.ai.enabled {
                    Ok(tool_text(s("AI 访问已在 hibernut 设置里关闭，开启后再试。", "AI access is off in hibernut settings. Turn it on to use this."), true))
                } else {
                    if now_ms() - scanned_at > 5 * 60_000 {
                        let _ = engine.scan(&no_progress);
                        scanned_at = now_ms();
                    }
                    let name = params["name"].as_str().unwrap_or("");
                    let args = params.get("arguments").cloned().unwrap_or(json!({}));
                    match engine.with_whole_index(|e| call(e, name, &args)) {
                        Ok(text) => Ok(tool_text(&text, false)),
                        Err(e) => Ok(tool_text(&format!("{e:#}"), true)),
                    }
                }
            }
            _ => Err(anyhow::anyhow!("method not found: {method}")),
        };
        let reply = match result {
            Ok(r) => json!({"jsonrpc":"2.0","id":id,"result":r}),
            Err(e) => json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":e.to_string()}}),
        };
        write_msg(&mut out, &reply)?;
    }
    Ok(())
}

fn write_msg(out: &mut impl Write, v: &Value) -> Result<()> {
    writeln!(out, "{}", serde_json::to_string(v)?)?;
    out.flush()?;
    Ok(())
}

fn tool_text(text: &str, is_error: bool) -> Value {
    json!({"content": [{"type": "text", "text": text}], "isError": is_error})
}

/// The tool list, in the current language (built per request, after the
/// language setting has been applied).
fn tools() -> Value {
    json!([
        {
            "name": "recall_memory",
            "description": s(
                "跨工具语义+全文搜索历史 AI 编程会话（Claude Code、Codex、Antigravity，含活跃与已归档会话）。优先用于查找过去的技术与代码决策原因、报错修复与配置记录。只读无需确认，返回双重脱敏的对话片段、前后相邻片段和完整出处（session_id、agent、title、project、date、turns、messages），之后可用 read_session 从对应的消息继续查看。最多返回约 8000 token：先放匹配的片段，再放相邻片段，并说明省略了多少。",
                "Recall verbatim passages from past AI coding sessions (Claude Code, Codex, Antigravity, including archived sessions) via hybrid semantic + BM25 search. Primary way to verify why past decisions were made or how past errors/bugs were fixed. Read-only (no approval needed); returns double-masked verbatim passages, neighboring context blocks, and full provenance (session_id, agent, title, project, date, turns, messages) for follow-up with read_session. Stops at about 8,000 tokens: matches come first, then context, and it says how much was left out."
            ),
            "inputSchema": {"type": "object", "required": ["query"], "properties": {
                "query": {"type": "string", "description": s("要搜索的自然语言问题、决策背景、报错信息或代码标识符（支持中英双语与代码）。", "Natural-language question, architectural rationale, exact error string, or code identifier (supports Chinese, English, and code).")},
                "agent": {"type": "string", "enum": ["claude", "codex", "agy"], "description": s("只看指定工具：claude、codex 或 agy。", "Filter to one tool: claude, codex, or agy.")},
                "project": {"type": "string", "description": s("只看项目路径包含这段文字的会话。", "Filter to sessions whose project path contains this text.")},
                "since_days": {"type": "integer", "description": s("只看最近 N 天内的记忆。", "Only recall passages from the last N days.")},
                "limit": {"type": "integer", "default": 8, "description": s("最多返回多少段匹配对话（1-30）。", "Max passages to return (1-30).")},
                "neighbors": {"type": "integer", "default": 1, "description": s("每条命中附带前后相邻片段数（0-3）。", "Neighboring context chunks (±N) around each hit (0-3).")}
            }}
        },
        {
            "name": "search_sessions",
            "description": s(
                "按关键词搜索过去的 AI 编程会话（Claude Code、Codex、Antigravity），包括已归档的和其他电脑上的。返回 id、标题、项目、日期和匹配片段。",
                "Search past AI coding sessions (Claude Code, Codex, Antigravity) by keyword, including archived sessions and those from other computers. Returns id, title, project, date, and a matching snippet."
            ),
            "inputSchema": {"type": "object", "properties": {
                "query": {"type": "string", "description": s("要在标题和对话中搜索的关键词，每个词都要出现；用英文双引号括起来的内容按原文匹配。留空则列出最近的会话。", "Keywords to search in titles and conversations. Every word must be there; put an exact phrase in double quotes. Leave empty to list recent sessions.")},
                "agent": {"type": "string", "enum": ["claude", "codex", "agy"]},
                "project": {"type": "string", "description": s("只看项目路径包含这段文字的会话。", "Filter to sessions whose project path contains this text.")},
                "since_days": {"type": "integer", "description": s("只看最近 N 天内有活动的会话。", "Only sessions active in the last N days.")},
                "limit": {"type": "integer", "default": 10}
            }}
        },
        {
            "name": "read_session",
            "description": s(
                "以 Markdown 读取会话对话（敏感信息已隐藏），已归档的也能读。每次最多返回约 8000 token，不会从消息中间断开（单条超过 4000 字符的会缩短）；没读完时会写明 next: offset=N，用它继续。last 可直接读结尾。",
                "Read a session's conversation as Markdown (secrets masked), including archived sessions. Returns about 8,000 tokens at most and never stops inside a message (one over 4,000 characters is shortened); if there are more it says `next: offset=N`, which reads on from there. Use `last` to read the end."
            ),
            "inputSchema": {"type": "object", "required": ["id"], "properties": {
                "id": {"type": "string", "description": s("完整会话 id，或至少前 8 位。", "Full session ID, or at least its first 8 characters.")},
                "include_tools": {"type": "boolean", "default": false, "description": s("包含工具调用和输出。", "Include tool calls and outputs.")},
                "offset": {"type": "integer", "default": 0, "description": s("跳过前面这么多条消息（工具调用也计数，不论是否显示）。消息编号从 1 开始，与 recall_memory 返回的 messages 一致：从第 N 条读起用 N-1。", "Skip this many messages (tool calls count, shown or not). Messages are numbered from 1, the same as `messages` in recall_memory: to start at number N, pass N-1.")},
                "limit": {"type": "integer", "default": 60, "description": s("最多返回多少条消息。", "Max messages to return.")},
                "last": {"type": "integer", "description": s("只读最后 N 条消息，代替 offset 和 limit。", "Read only the last N messages, instead of offset and limit.")}
            }}
        },
        {
            "name": "session_stats",
            "description": s(
                "使用统计：按工具、月份、模型和项目查看会话数、磁盘占用和备份情况。",
                "Usage stats: session counts by tool, month, model, and project, plus disk usage and backups."
            ),
            "inputSchema": {"type": "object", "properties": {}}
        },
        {
            "name": "restore_session",
            "description": s(
                "请求恢复已归档或其他电脑上的会话，以便继续对话。需要用户在 hibernut 里确认，可用返回的请求 id 调用 check_request 查看结果。",
                "Request to restore an archived session (or one from another computer) so it can be resumed. Creates a request to approve in hibernut and returns an id for check_request."
            ),
            "inputSchema": {"type": "object", "required": ["id"], "properties": {
                "id": {"type": "string"},
                "as_new": {"type": "boolean", "default": false, "description": s("另存为新会话，不复用原来的 id。", "Save as a new session instead of reusing the original ID.")},
                "project_dir": {"type": "string", "description": s("项目在这台电脑上的路径（如果路径不一样）。", "Where the project lives on this computer, if different.")}
            }}
        },
        {
            "name": "archive_sessions",
            "description": s(
                "请求归档旧会话（压缩后留在本机，随时可以恢复）。需要用户在 hibernut 里确认。",
                "Request to archive old sessions (compressed on this computer, restorable anytime). Creates a request the user must approve in hibernut."
            ),
            "inputSchema": {"type": "object", "properties": {
                "older_than_days": {"type": "integer", "description": s("多少天没修改才算旧，默认按 hibernut 的设置。", "How many days without changes count as old. Default: hibernut's setting.")},
                "ids": {"type": "array", "items": {"type": "string"}, "description": s("指定要归档的会话，而不是所有旧会话。", "Specific sessions instead of all old sessions.")}
            }}
        },
        {
            "name": "check_request",
            "description": s(
                "查看用户是否同意了恢复或归档请求，以及结果。",
                "Check whether the user approved a restore or archive request, and view the result."
            ),
            "inputSchema": {"type": "object", "required": ["request_id"], "properties": {"request_id": {"type": "string"}}}
        }
    ])
}

pub fn call(engine: &mut Engine, name: &str, a: &Value) -> Result<String> {
    anyhow::ensure!(
        engine.cfg.ai.enabled,
        "{}",
        s("AI 访问已在 hibernut 设置里关闭，开启后再试。", "AI access is off in hibernut settings. Turn it on to use this.")
    );
    match name {
        "recall_memory" => recall_memory(engine, a),
        "search_sessions" => search(engine, a),
        "read_session" => read(engine, a),
        "session_stats" => stats(engine),
        "restore_session" => {
            let row = engine.resolve(a["id"].as_str().context(s("缺少 id", "Missing id"))?)?;
            if row.state == State::Local && !a["as_new"].as_bool().unwrap_or(false) {
                return Ok(crate::t!("会话 {} 已经在这台电脑上，不需要恢复。", "Session {} is already on this computer, so there is nothing to restore.", row.session_id));
            }
            let payload = json!({"key": row.key, "as_new": a["as_new"], "project_dir": a["project_dir"]});
            let summary = crate::t!("恢复会话「{}」（{}）", "Restore session \"{}\" ({})", crate::redact::mask(&row.meta.title), row.agent.name());
            new_request(engine, "restore", &payload, &summary)
        }
        "archive_sessions" => {
            let given = strings(a, "ids")?;
            let ids = Some(&given).filter(|ids| !ids.is_empty());
            let keys: Vec<String> = match ids {
                Some(ids) => ids.iter().map(|i| engine.resolve(i).map(|r| r.key)).collect::<Result<_>>()?,
                _ => {
                    let idle = whole(a, "older_than_days")?.map_or(engine.default_idle_ms(), |d| days_ms(d.max(1)));
                    engine.select_archive(&ArchiveSelect { idle_ms: Some(idle), ..Default::default() })?.keys()
                }
            };
            if keys.is_empty() {
                return Ok(s("没有可以归档的会话。", "No sessions to archive.").into());
            }
            let rows: Vec<_> = keys.iter().filter_map(|k| engine.index.session(k).ok().flatten()).collect();
            let bytes: u64 = rows.iter().map(|r| r.size).sum();
            // Whoever approves it has to see which ones it is about.
            let mut names: Vec<_> = rows.iter().take(3).map(|r| format!("{}{}{}", s("「", "\""), crate::redact::mask(&r.meta.title), s("」", "\""))).collect();
            if rows.len() > names.len() {
                names.push(crate::t!("另外 {} 个", "and {} more", rows.len() - names.len()));
            }
            let summary = crate::t!("归档 {} 个会话，共 {}：{}", "Archive {} session(s), {} in total: {}", keys.len(), human_bytes(bytes), names.join(s("、", ", ")));
            new_request(engine, "archive", &json!({"keys": keys, "named": ids.is_some()}), &summary)
        }
        "check_request" => {
            let id = a["request_id"].as_str().context(s("缺少 request_id", "Missing request_id"))?;
            let r = engine.index.request(id)?.context(s("找不到这个请求", "No such request"))?;
            Ok(match r.status.as_str() {
                "pending" => crate::t!("请求 {} 还在等用户确认：{}", "Request {} is waiting for user approval: {}", r.id, r.summary),
                "approved" => crate::t!("用户已同意并完成。{}", "Approved and done. {}", r.result),
                "denied" => s("用户拒绝了这个请求。", "The user declined this request.").to_string(),
                "failed" => crate::t!("执行失败：{}", "It failed: {}", r.result),
                s => s.to_string(),
            })
        }
        _ => anyhow::bail!("{}", crate::t!("未知工具：{name}", "Unknown tool: {name}")),
    }
}

fn new_request(engine: &Engine, kind: &str, payload: &Value, summary: &str) -> Result<String> {
    let id = uuid::Uuid::new_v4().simple().to_string()[..8].to_string();
    engine.index.add_request(&id, kind, &payload.to_string(), summary)?;
    Ok(crate::t!(
        "已创建请求 {id}：{summary}。\n需要用户在 hibernut 里确认（网页界面会提示，或运行 `hibernut approve {id}`）。之后可以用 check_request 查看结果。",
        "Created request {id}: {summary}.\nApprove it in the hibernut web UI or run `hibernut approve {id}`. Then call check_request for the result."
    ))
}

/// A list of strings, empty if left out. One of another shape is refused:
/// ignoring it would mean "all old sessions" where a few were meant.
fn strings(a: &Value, name: &str) -> Result<Vec<String>> {
    match &a[name] {
        Value::Null => Ok(vec![]),
        v => serde_json::from_value(v.clone()).with_context(|| crate::t!("{name} 应该是字符串数组", "{name} must be a list of strings")),
    }
}

/// A whole number, also if it was sent as text. None if left out.
fn whole(a: &Value, name: &str) -> Result<Option<i64>> {
    let v = &a[name];
    let n = v.as_i64().or_else(|| v.as_f64().filter(|f| f.fract() == 0.0).map(|f| f as i64)).or_else(|| v.as_str()?.trim().parse().ok());
    anyhow::ensure!(n.is_some() || v.is_null(), "{}", crate::t!("{name} 应该是整数", "{name} must be a whole number"));
    Ok(n)
}

fn agent_arg(a: &Value) -> Result<Option<AgentKind>> {
    let raw = a["agent"].as_str().map(str::trim).filter(|s| !s.is_empty());
    raw.map(|raw| AgentKind::parse(raw).with_context(|| crate::t!("不认识的工具 {raw}（可选 claude / codex / agy）", "Unknown tool {raw} (choose claude / codex / agy)"))).transpose()
}

/// Turn down a request that still waits; one that was carried out stays as it is.
pub fn deny_request(engine: &Engine, id: &str) -> Result<String> {
    let r = engine.index.request(id)?.context(s("找不到这个请求", "No such request"))?;
    anyhow::ensure!(r.status == "pending", "{}", already_handled(&r.status));
    engine.index.set_request(&r.id, "denied", "")?;
    Ok(r.summary)
}

fn already_handled(status: &str) -> String {
    let how = match status {
        "approved" => s("已同意", "approved"),
        "denied" => s("已拒绝", "declined"),
        "failed" => s("执行失败", "failed"),
        other => other,
    };
    crate::t!("这个请求已经处理过了（{how}）", "This request was already handled ({how})")
}

/// Whether an approved request would have to wait until the recovery key is saved.
pub fn check_recovery_key(engine: &Engine, id: &str) -> Result<()> {
    let Some(r) = engine.index.request(id)?.filter(|r| r.kind == "archive" && r.status == "pending") else { return Ok(()) };
    let p: Value = serde_json::from_str(&r.payload)?;
    engine.check_recovery_key(&serde_json::from_value::<Vec<String>>(p["keys"].clone())?)
}

/// Carry out an approved request.
pub fn execute_request(engine: &mut Engine, id: &str) -> Result<String> {
    let r = engine.index.request(id)?.context(s("找不到这个请求", "No such request"))?;
    anyhow::ensure!(r.status == "pending", "{}", already_handled(&r.status));
    let p: Value = serde_json::from_str(&r.payload)?;
    let res: Result<String> = match r.kind.as_str() {
        "restore" => {
            let key = p["key"].as_str().context("bad payload")?;
            let project_dir = p["project_dir"].as_str().filter(|s| !s.is_empty()).map(str::to_string);
            let opts = RestoreOpts { as_new: p["as_new"].as_bool().unwrap_or(false), project_dir, ..Default::default() };
            engine.restore(key, &opts).map(|rep| {
                let mut s = crate::t!("已恢复 {} 个文件。", "Restored {} file(s).", rep.files);
                if let Some(also) = rep.also_text() {
                    s.push_str(&format!(" {also}"));
                }
                if let Some(cmd) = rep.resume {
                    s.push_str(&crate::t!(" {}：{cmd}", " {}: {cmd}", crate::agents::resume_label()));
                }
                s
            })
        }
        "archive" => {
            let keys: Vec<String> = serde_json::from_value(p["keys"].clone())?;
            // Approved maybe days later: unless they were asked for by name, one
            // that was just restored stays.
            let sel = ArchiveSelect { batch: p["named"].as_bool() != Some(true), ids: Some(keys), ..Default::default() };
            engine.archive_selected(&sel, crate::engine::ArchiveMode::Keep, false, &no_progress).and_then(|rep| {
                // Not one worked: that is a failure, not "archived 0".
                if let (true, Some(f)) = (rep.archived.is_empty(), rep.failed.first()) {
                    anyhow::bail!("{}", crate::t!("没有归档任何会话：{}", "Nothing was archived: {}", f.reason));
                }
                let mut s = crate::t!("已归档 {} 个会话，本机省出 {}。", "Archived {} session(s), freeing {} locally.", rep.archived.len(), human_bytes(rep.freed));
                if !rep.skipped_in_use.is_empty() {
                    s.push_str(&crate::t!(" {} 个正在使用，已跳过。", " Skipped {} in use.", rep.skipped_in_use.len()));
                }
                let rest: Vec<_> = rep.failed.iter().chain(&rep.skipped_grace).chain(&rep.skipped).collect();
                if let Some(i) = rest.first() {
                    s.push_str(&crate::t!(" {} 个没有归档：{}", " {} not archived: {}", rest.len(), i.reason));
                }
                Ok(s)
            })
        }
        k => Err(anyhow::anyhow!("{}", crate::t!("未知请求类型 {k}", "Unknown request type {k}"))),
    };
    match res {
        Ok(s) => {
            engine.index.set_request(&r.id, "approved", &s)?;
            Ok(s)
        }
        // Nothing was tried. It can be approved again once the key is saved.
        Err(e) if KeyError::of(&e) == Some(KeyError::RecoveryKeyUnconfirmed) => Err(e),
        Err(e) => {
            engine.index.set_request(&r.id, "failed", &format!("{e:#}"))?;
            Err(e)
        }
    }
}

/// How much one answer may take of the AI's context, in tokens.
const MAX_TOKENS: usize = 8000;
/// Characters of one message or passage. Always fits into an answer.
const CLIP: usize = 4000;

/// Fills an answer up to `MAX_TOKENS`, whole pieces only.
#[derive(Default)]
struct Pack {
    /// In quarters of a token.
    used: usize,
    pieces: usize,
}

impl Pack {
    /// A rough count that fits every model: a token for a Chinese character, a
    /// quarter for any other.
    fn cost(text: &str) -> usize {
        let wide = |c: char| crate::memory::is_cjk(c) || matches!(c as u32, 0x3000..=0x303F | 0xFF00..=0xFFEF);
        text.chars().map(|c| if wide(c) { 4 } else { 1 }).sum()
    }

    /// What is in the answer in any case.
    fn reserve(&mut self, text: &str) {
        self.used += Self::cost(text);
    }

    /// Is there room for this? The first piece always goes in: with nothing in
    /// it, an answer would lead nowhere.
    fn add(&mut self, text: &str) -> bool {
        let cost = Self::cost(text);
        let fits = self.pieces == 0 || self.used + cost <= MAX_TOKENS * 4;
        if fits {
            self.used += cost;
            self.pieces += 1;
        }
        fits
    }
}

fn recall_memory(engine: &mut Engine, a: &Value) -> Result<String> {
    let q = a["query"].as_str().context(s("缺少 query", "Missing query"))?.trim();
    anyhow::ensure!(!q.is_empty(), "{}", s("query 不能为空", "query must not be empty"));
    let agent = agent_arg(a)?;
    let project = a.get("project").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let since_ms = whole(a, "since_days")?.filter(|&d| d > 0).map(|d| now_ms() - days_ms(d));
    let limit = whole(a, "limit")?.unwrap_or(8).clamp(1, 30) as usize;
    let neighbors = whole(a, "neighbors")?.unwrap_or(1).clamp(0, 3) as usize;

    let rq = crate::memory::RecallQuery { query: q.to_string(), agent, project, since_ms, limit, neighbors, ..Default::default() };
    if !crate::memory::paused(engine)? {
        crate::memory::catch_up(engine, crate::memory::CATCH_UP, || true)?;
    }
    let res = engine.recall(&rq)?;
    if res.hits.is_empty() {
        return Ok(crate::t!(
            "没有找到与「{q}」匹配的记忆片段（模式：{}，已索引 {}/{} 个会话）。",
            "No verbatim memory passages matched \"{q}\" (mode: {}, {}/{} sessions indexed).",
            res.mode.as_str(),
            res.coverage.fts_indexed_sessions,
            res.coverage.discovered_sessions
        ));
    }

    let intro = |n: usize| {
        crate::t!(
            "找到 {} 段匹配对话（模式：{} · {} ms）：\n",
            "Recalled {} verbatim memory passages (mode: {} · {} ms):\n",
            n,
            res.mode.as_str(),
            res.elapsed_ms
        )
    };
    let mut note = String::new();
    if !res.coverage.complete {
        note = crate::t!(
            "注意：目前只索引了 {}/{} 个会话，结果可能不全。\n",
            "Note: only {}/{} sessions are indexed so far, so this may be incomplete.\n",
            res.coverage.fts_indexed_sessions,
            res.coverage.discovered_sessions
        );
    }
    let left_out = |hits: usize, near: usize| {
        crate::t!(
            "\n为控制长度，省略了 {hits} 段匹配和 {near} 段相邻片段。可以用 project、agent 或 since_days 缩小范围，或用 read_session 阅读。\n",
            "\nLeft out to keep this short: {hits} more matching and {near} neighboring passages. Narrow it down with project, agent or since_days, or read on with read_session.\n"
        )
    };
    let tip = s(
        "\n提示：如需阅读某条记忆前后的完整对话，请用对应的 session_id 调用 read_session，offset 取 messages 起始编号减 1（或更小）。",
        "\nTip: To read more around a passage, call read_session with its session_id and an offset of the first message number minus 1 (or less).",
    );
    let mut pack = Pack::default();
    for text in [&intro(limit), &note, &left_out(999, 999), tip] {
        pack.reserve(text);
    }

    // First the matches, the best ones first.
    let mut shown: Vec<(&RecallHit, String, Vec<(u32, String)>)> = vec![];
    for (i, h) in res.hits.iter().enumerate() {
        let date = chrono::DateTime::from_timestamp_millis(h.ts)
            .map(|dt| dt.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string())
            .unwrap_or_default();
        let head = format!(
            "\n### [{}] {}\n- session_id: {}\n- agent: {} ({})\n- project: {}\n- date: {}\n- turns: {}..{}\n- messages: {}\n- state: {}\n- score: {:.3}\n",
            i + 1,
            if h.title.is_empty() { s("(无标题)", "(untitled)") } else { &h.title },
            h.session_id,
            h.agent.name(),
            h.agent.slug(),
            h.project,
            date,
            h.turn_start,
            h.turn_end,
            range(h.message_start, h.message_end),
            h.state.as_str(),
            h.score
        );
        let text = format!("\n[verbatim passage · messages {}]\n{}\n", range(h.message_start, h.message_end), crate::redact::clip(&h.text, CLIP));
        if !pack.add(&format!("{head}{text}")) {
            break;
        }
        shown.push((h, head, vec![(h.chunk_idx, text)]));
    }
    // Then what is around them while there is room, the nearest first. No
    // passage twice, also if it is next to two matches or is one itself.
    let mut printed: HashSet<(&str, u32)> = shown.iter().map(|(h, ..)| (h.key.as_str(), h.chunk_idx)).collect();
    let mut dropped: HashSet<(&str, u32)> = HashSet::new();
    for d in 1..=neighbors as u32 {
        for (h, _, texts) in &mut shown {
            for nb in h.before.iter().chain(&h.after).filter(|nb| nb.chunk_idx.abs_diff(h.chunk_idx) == d) {
                let id = (h.key.as_str(), nb.chunk_idx);
                if printed.contains(&id) || dropped.contains(&id) {
                    continue;
                }
                let side = if nb.chunk_idx < h.chunk_idx { "before" } else { "after" };
                let text = format!("\n[context {side} · messages {}]\n{}\n", range(nb.message_start, nb.message_end), crate::redact::clip(&nb.text, CLIP));
                if pack.add(&text) {
                    printed.insert(id);
                    texts.push((nb.chunk_idx, text));
                } else {
                    dropped.insert(id);
                }
            }
        }
    }

    let mut out = intro(shown.len()) + &note;
    for (_, head, texts) in &mut shown {
        texts.sort_by_key(|t| t.0);
        out.push_str(head);
        out.extend(texts.iter().map(|t| t.1.as_str()));
    }
    let hits: HashSet<(&str, u32)> = res.hits.iter().map(|h| (h.key.as_str(), h.chunk_idx)).filter(|id| !printed.contains(id)).collect();
    let near = dropped.difference(&hits).count();
    if !hits.is_empty() || near > 0 {
        out.push_str(&left_out(hits.len(), near));
    }
    out.push_str(tip);
    Ok(out)
}

/// Messages numbered from 1, as `read_session` and the passages show them.
fn range(first: u32, last: u32) -> String {
    format!("{}..{}", first + 1, last + 1)
}

fn search(engine: &Engine, a: &Value) -> Result<String> {
    let q = a["query"].as_str().unwrap_or("").to_string();
    let limit = whole(a, "limit")?.unwrap_or(10).clamp(1, 50) as usize;
    let f = Filter {
        agent: agent_arg(a)?,
        query: if q.trim().is_empty() { None } else { Some(q.clone()) },
        ..Default::default()
    };
    let (rows, _) = engine.index.list_sessions(&f)?;
    let since = whole(a, "since_days")?.filter(|&d| d > 0).map(|d| now_ms() - days_ms(d));
    let project = a["project"].as_str().map(|s| s.to_lowercase());
    let mut out = String::new();
    let clean = |t: &str| crate::redact::for_output(t, true);
    let rows: Vec<_> = rows
        .into_iter()
        .filter(|r| since.is_none_or(|s| r.mtime >= s) && project.as_ref().is_none_or(|p| r.meta.project.to_lowercase().contains(p)))
        .collect();
    let total = rows.len();
    let n = total.min(limit);
    for r in rows.into_iter().take(limit) {
        let when = chrono::DateTime::from_timestamp_millis(r.mtime).map(|t| t.with_timezone(&chrono::Local).format("%Y-%m-%d").to_string()).unwrap_or_default();
        out.push_str(&format!(
            "- id: {}\n  title: {}\n  tool: {} · {} · {} {} · {}\n  project: {}\n  where: {}\n",
            r.session_id,
            clean(&r.meta.title),
            r.agent.name(),
            when,
            r.meta.turns,
            s("轮", "turns"),
            r.state.label(),
            clean(&r.meta.project),
            engine.device_label(&r.device)
        ));
        if !q.is_empty() {
            let snip = engine.index.snippet(&r.key, &q)?;
            if !snip.is_empty() {
                out.push_str(&format!("  match: …{}…\n", clean(&snip)));
            }
        }
    }
    if n == 0 {
        return Ok(s("没有找到匹配的会话。", "No matching sessions.").into());
    }
    Ok(crate::t!("找到 {total} 个会话，显示前 {}：\n{out}", "Found {total} sessions, showing the first {}:\n{out}", n))
}

fn read(engine: &Engine, a: &Value) -> Result<String> {
    let row = engine.resolve(a["id"].as_str().context(s("缺少 id", "Missing id"))?)?;
    let (row, messages) = engine.transcript(&row.key, None)?;
    let include_tools = a["include_tools"].as_bool().unwrap_or(false);
    let offset = whole(a, "offset")?.unwrap_or(0).max(0) as usize;
    let limit = whole(a, "limit")?.unwrap_or(60).clamp(1, 400) as usize;
    let total = messages.len();
    if offset > 0 && offset >= total {
        return Ok(crate::t!("没有更多消息了：这个会话共 {total} 条（含工具调用）。", "No more messages: this session has {total} (counting tool calls)."));
    }
    let hide = engine.cfg.ai.mask_secrets;
    let opts = |first| RenderOpts { tools: include_tools, clip: CLIP, hide, first };
    let title = to_markdown(&crate::redact::one_line(&crate::redact::for_output(&row.meta.title, hide), 200), &[], opts(0));
    let title = crate::transcript::with_note(title, engine.continues_text(&row, hide));
    let header = |from: usize, to: usize, more: &str| {
        crate::t!(
            "会话 {} · {} · 项目 {} · 模型 {} · 第 {}-{} 条消息，共 {} 条（含工具调用）\n{more}\n",
            "session {} · {} · project {} · model {} · messages {}-{} of {} (counting tool calls)\n{more}\n",
            row.session_id,
            row.agent.name(),
            crate::redact::for_output(&row.meta.project, hide),
            row.meta.model,
            from,
            to,
            total
        )
    };
    let earlier = |at: usize| crate::t!("更早的没有放下，从这里读起：offset={at}\n", "Not all of them fit. Earlier ones: offset={at}\n");
    let mut pack = Pack::default();
    for text in [&header(total, total, &earlier(total)), &title] {
        pack.reserve(text);
    }
    // Only the messages that are shown count, each with its number.
    let shown: Vec<usize> = (0..total).filter(|&i| include_tools || messages[i].role != Role::Tool).collect();
    let mut fits = |i: usize| {
        let md = to_markdown("", &messages[i..i + 1], opts(i));
        // Without the line for the title.
        let md = md.split_once("\n\n").map(|(_, md)| md.to_string()).unwrap_or_default();
        pack.add(&md).then_some(md)
    };
    if let Some(last) = whole(a, "last")?.filter(|&n| n > 0) {
        // From the end backwards, as the end is what was asked for.
        let asked = &shown[shown.len().saturating_sub(last.min(400) as usize)..];
        let mut texts: Vec<String> = asked.iter().rev().map_while(|&i| fits(i)).collect();
        texts.reverse();
        let from = asked.get(asked.len() - texts.len()).map_or(total, |i| i + 1);
        let more = if texts.len() < asked.len() { earlier(asked[0]) } else { String::new() };
        return Ok(header(from, total, &more) + &title + &texts.concat());
    }
    let here = &shown[shown.partition_point(|&i| i < offset)..];
    let texts: Vec<String> = here.iter().take(limit).map_while(|&i| fits(i)).collect();
    // Up to and including the last one shown, or all there is if none follows.
    let end = if texts.len() < here.len() { here[texts.len() - 1] + 1 } else { total };
    let more = if end < total { format!("next: offset={end}\n") } else { String::new() };
    Ok(header((offset + 1).min(total), end, &more) + &title + &texts.concat())
}

fn stats(engine: &Engine) -> Result<String> {
    let o = engine.overview()?;
    let (rows, _) = engine.index.list_sessions(&Filter::default())?;
    let mut by_month: std::collections::BTreeMap<String, u32> = Default::default();
    let mut by_model: std::collections::HashMap<String, u32> = Default::default();
    let mut by_project: std::collections::HashMap<String, (u32, u64)> = Default::default();
    for r in &rows {
        let t = if r.meta.started > 0 { r.meta.started } else { r.mtime };
        if let Some(d) = chrono::DateTime::from_timestamp_millis(t) {
            *by_month.entry(d.format("%Y-%m").to_string()).or_default() += 1;
        }
        if !r.meta.model.is_empty() {
            *by_model.entry(r.meta.model.clone()).or_default() += 1;
        }
        let p = by_project.entry(r.meta.project_name()).or_default();
        p.0 += 1;
        p.1 += r.size;
    }
    let mut out = crate::t!(
        "{} 个会话 · 原始大小 {} · 本机占用 {} · 备份 {}（压缩 {:.1} 倍）· 已归档 {} · {} 台电脑\n\n",
        "{} sessions · original {} · local {} · backups {} ({:.1}x compressed) · archived {} · {} computers\n\n",
        o.sessions,
        human_bytes(o.raw_bytes),
        human_bytes(o.local_bytes),
        human_bytes(o.stored_bytes),
        o.ratio,
        o.archived,
        o.devices
    );
    out.push_str(s("按工具：\n", "By tool:\n"));
    for a in &o.agents {
        out.push_str(&crate::t!("- {}：{} 个会话，{}\n", "- {}: {} sessions, {}\n", a.name, a.sessions, human_bytes(a.raw)));
    }
    out.push_str(s("\n按月份：\n", "\nBy month:\n"));
    for (m, n) in by_month.iter().rev().take(12) {
        out.push_str(&format!("- {m}: {n}\n"));
    }
    let mut models: Vec<_> = by_model.into_iter().collect();
    models.sort_by_key(|m| std::cmp::Reverse(m.1));
    out.push_str(s("\n按模型：\n", "\nBy model:\n"));
    for (m, n) in models.iter().take(10) {
        out.push_str(&format!("- {m}: {n}\n"));
    }
    let mut projects: Vec<_> = by_project.into_iter().collect();
    projects.sort_by_key(|p| std::cmp::Reverse(p.1 .0));
    out.push_str(s("\n项目排行：\n", "\nTop projects:\n"));
    for (p, (n, b)) in projects.iter().take(15) {
        out.push_str(&crate::t!("- {p}：{n} 个会话，{}\n", "- {p}: {n} sessions, {}\n", human_bytes(*b)));
    }
    Ok(out)
}

/// The command line to register. Run from the desktop app (the UI's install
/// button), the running program is `hibernut-desktop`, which ignores `mcp` and
/// opens a window: use the `hibernut` next to it instead.
fn cli_exe(exe: std::path::PathBuf) -> std::path::PathBuf {
    if exe.file_stem().is_some_and(|n| n.eq_ignore_ascii_case("hibernut-desktop")) {
        let cli = exe.with_file_name(format!("hibernut{}", std::env::consts::EXE_SUFFIX));
        if cli.exists() {
            return cli;
        }
    }
    exe
}

/// The tools that change something: they only file a request the user has to
/// approve in hibernut. All the others just read.
const ASKS_FIRST: [&str; 2] = ["restore_session", "archive_sessions"];

/// Where Antigravity (app and command line alike) looks for MCP servers.
/// https://antigravity.google/docs/mcp
fn agy_config() -> std::path::PathBuf {
    dirs::home_dir().unwrap_or_default().join(".gemini").join("config").join("mcp_config.json")
}

/// Written out, as the usual order of the keys is easier to read.
fn agy_snippet(exe: &str) -> String {
    let exe = Value::from(exe);
    format!("{{\n  \"mcpServers\": {{\n    \"hibernut\": {{\n      \"command\": {exe},\n      \"args\": [\"mcp\"]\n    }}\n  }}\n}}")
}

/// For the settings page: how to connect by hand, and what the tools may do.
pub fn info() -> Result<Value> {
    let exe = cli_exe(std::env::current_exe()?).to_string_lossy().to_string();
    let tools = tools();
    let tools: Vec<Value> = tools.as_array().into_iter().flatten().map(|t| json!({"name": t["name"], "asks_first": ASKS_FIRST.iter().any(|n| t["name"] == *n)})).collect();
    Ok(json!({
        "command": exe,
        "antigravity": {"file": agy_config(), "json": agy_snippet(&exe)},
        "tools": tools
    }))
}

/// What became of adding hibernut to one tool.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Installed {
    pub ok: bool,
    pub text: String,
    /// To run by hand where it didn't work.
    pub command: Option<String>,
}

impl From<String> for Installed {
    fn from(text: String) -> Self {
        Installed { ok: true, text, command: None }
    }
}

/// Register hibernut with AI tools' MCP config.
pub fn install(targets: &[String], dry_run: bool) -> Result<Vec<Installed>> {
    let exe = cli_exe(std::env::current_exe()?).to_string_lossy().to_string();
    let mut done: Vec<Installed> = vec![];
    for t in targets {
        match AgentKind::parse(t) {
            Some(AgentKind::Claude) => {
                let cmd = format!("claude mcp add --scope user hibernut -- {} mcp", agents::shell_quote(&exe));
                if dry_run {
                    done.push(crate::t!("会运行：{cmd}", "Would run: {cmd}").into());
                    continue;
                }
                let st = std::process::Command::new("claude")
                    .args(["mcp", "add", "--scope", "user", "hibernut", "--", &exe, "mcp"])
                    .output();
                match st {
                    // It fails if there already is one of that name.
                    Ok(o) if [&o.stdout, &o.stderr].iter().any(|t| String::from_utf8_lossy(t).contains("already exists")) => {
                        done.push(s("Claude Code：已添加过", "Claude Code: already added").to_string().into())
                    }
                    Ok(o) if o.status.success() => done.push(s("Claude Code：已添加", "Claude Code: added").to_string().into()),
                    _ => done.push(Installed {
                        ok: false,
                        text: s("Claude Code：没能自动添加，请在终端里运行这条命令", "Claude Code: couldn't be added automatically. Run this command in a terminal").into(),
                        command: Some(cmd),
                    }),
                }
            }
            Some(AgentKind::Codex) => {
                let dir = std::env::var_os("CODEX_HOME").map(std::path::PathBuf::from).unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join(".codex"));
                let file = dir.join("config.toml");
                let block = format!("\n[mcp_servers.hibernut]\ncommand = {}\nargs = [\"mcp\"]\n", toml_str(&exe));
                let existing = std::fs::read_to_string(&file).unwrap_or_default();
                if existing.contains("[mcp_servers.hibernut]") {
                    done.push(s("Codex：已添加过", "Codex: already added").to_string().into());
                } else if dry_run {
                    done.push(crate::t!("将在 {} 末尾添加：{block}", "Would append to {}:{block}", file.display()).into());
                } else {
                    std::fs::create_dir_all(&dir)?;
                    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&file)?;
                    f.write_all(block.as_bytes())?;
                    done.push(crate::t!("Codex：已写入 {}", "Codex: written to {}", file.display()).into());
                }
            }
            Some(AgentKind::Agy) => {
                let snippet = agy_snippet(&exe);
                done.push(
                    crate::t!(
                        "Antigravity：把下面这段加进 {}\n{snippet}",
                        "Antigravity: add this to {}\n{snippet}",
                        agy_config().display()
                    )
                    .into(),
                );
            }
            None => done.push(Installed {
                ok: false,
                text: crate::t!("不认识的工具：{t}（可选 claude / codex / agy）", "Unknown tool: {t} (choose claude / codex / agy)"),
                command: None,
            }),
        }
    }
    Ok(done)
}

fn toml_str(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

#[cfg(test)]
mod pack_tests {
    use super::*;

    #[test]
    fn counts_chinese_in_full_and_the_rest_by_quarters() {
        assert_eq!(Pack::cost("检查点，"), 16);
        assert_eq!(Pack::cost("checkpoint 😀"), 12);
        let mut p = Pack::default();
        assert!(p.add(&"中".repeat(MAX_TOKENS - 1)));
        assert!(!p.add("two words"), "no part of it");
        assert!(p.add("four"));
        assert!(!p.add("x"));
        // Too long by itself: still in, or asking again would give the same.
        let mut p = Pack::default();
        p.reserve("title");
        assert!(p.add(&"中".repeat(MAX_TOKENS + 1)));
        assert!(!p.add("x"));
    }
}

#[cfg(test)]
mod cli_exe_tests {
    use super::{call, cli_exe, tools};
    use crate::config::Paths;
    use crate::engine::Engine;
    use serde_json::json;

    #[test]
    fn desktop_app_registers_the_cli_next_to_it() {
        let d = tempfile::tempdir().unwrap();
        let desktop = d.path().join(format!("hibernut-desktop{}", std::env::consts::EXE_SUFFIX));
        let cli = d.path().join(format!("hibernut{}", std::env::consts::EXE_SUFFIX));
        // No CLI beside it: keep what we have.
        assert_eq!(cli_exe(desktop.clone()), desktop);
        std::fs::write(&cli, b"").unwrap();
        assert_eq!(cli_exe(desktop), cli);
        assert_eq!(cli_exe(cli.clone()), cli);
    }

    #[test]
    fn recall_memory_tool_exposed_and_respects_ai_enabled() {
        let list = tools();
        let arr = list.as_array().expect("tools array");
        // Every tool that files a request is told apart from those that read.
        for t in arr {
            let asks = t["description"].as_str().unwrap().contains("request to approve") || t["description"].as_str().unwrap().contains("request the user must approve");
            let zh = t["description"].as_str().unwrap().contains("需要用户在 hibernut 里确认");
            assert_eq!(super::ASKS_FIRST.iter().any(|n| t["name"] == *n), asks || zh, "{}", t["name"]);
        }
        let rm = arr.iter().find(|t| t["name"] == "recall_memory").expect("recall_memory tool registered");
        assert_eq!(rm["inputSchema"]["required"], json!(["query"]));
        assert!(rm["inputSchema"]["properties"]["neighbors"].is_object());

        let tmp = tempfile::tempdir().unwrap();
        let paths = Paths { config_file: tmp.path().join("config.toml"), data_dir: tmp.path().join("data") };
        let mut cfg = crate::config::Config::load_or_init(&paths).unwrap();
        let claude_dir = tmp.path().join("claude");
        cfg.agents.claude_dir = Some(claude_dir.clone());
        cfg.agents.codex_dir = Some(tmp.path().join("codex"));
        cfg.agents.agy_cli_dir = Some(tmp.path().join("agy-cli"));
        cfg.agents.agy_ide_dir = Some(tmp.path().join("agy-ide"));
        cfg.save(&paths).unwrap();

        let sid = "12345678-1111-4222-8333-944455556666";
        let secret = "sk-ant-api03-SUPERSECRETKEY9876543210";
        let pdir = claude_dir.join(crate::agents::claude::project_dir_name("/work/demo-app"));
        std::fs::create_dir_all(&pdir).unwrap();
        let lines = [
            json!({"type":"user","cwd":"/work/demo-app","sessionId":sid,"timestamp":"2026-12-01T10:00:00Z","message":{"role":"user","content":"为什么我们选了 pure-Rust candle 而不是 ONNX？"}}),
            json!({"type":"assistant","cwd":"/work/demo-app","sessionId":sid,"message":{"model":"claude-opus-5-5","content":[{"type":"text","text":format!("因为 pure-Rust candle 免去跨平台 C++ 动态库编译，注意隐藏密钥 {secret}")}]}}),
        ];
        let body: String = lines.iter().map(|l| format!("{l}\n")).collect();
        std::fs::write(pdir.join(format!("{sid}.jsonl")), body).unwrap();

        let mut engine = Engine::open_at(paths).unwrap();
        engine.cfg.ai.enabled = false;
        let err = call(&mut engine, "recall_memory", &json!({"query": "candle"})).unwrap_err();
        assert!(err.to_string().contains("AI"), "expected AI disabled error, got: {err}");

        engine.cfg.ai.enabled = true;
        // `serve` does this before the first call.
        engine.scan(&crate::engine::no_progress).unwrap();
        let out = call(&mut engine, "recall_memory", &json!({"query": "candle ONNX", "neighbors": 1})).unwrap();
        assert!(out.contains(sid), "expected provenance session_id in output:\n{out}");
        assert!(out.contains("candle"), "expected verbatim hit in output:\n{out}");
        assert!(out.contains("turns: 1..1") && out.contains("messages: 1..2"), "expected where it is:\n{out}");
        assert!(!out.contains(secret), "secret leaked in MCP recall_memory output:\n{out}");
        assert!(engine.index.requests(false).unwrap().is_empty(), "recall_memory must be read-only with no approval request");
    }
}
