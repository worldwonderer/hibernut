//! MCP server (stdio, JSON-RPC 2.0) so an AI assistant can search and read
//! your past sessions. Reading is direct; anything that changes files
//! (restore, archive) becomes a request you approve in hibernut first.

use crate::agents::{self, AgentKind};
use crate::engine::{no_progress, Engine, RestoreOpts};
use crate::i18n::{self, s};
use crate::index::{Filter, State};
use crate::transcript::{RenderOpts, Role};
use crate::util::{human_bytes, now_ms};
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::io::{BufRead, Write};

const PROTOCOL: &str = "2025-06-18";

pub fn serve() -> Result<()> {
    let mut engine = Engine::open()?;
    let stdin = std::io::stdin();
    let mut out = std::io::stdout();
    let mut scanned_at = 0i64;
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(e) => {
                write_msg(&mut out, &json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":e.to_string()}}))?;
                continue;
            }
        };
        let id = msg.get("id").cloned();
        let method = msg["method"].as_str().unwrap_or("");
        let params = msg.get("params").cloned().unwrap_or(json!({}));
        let Some(id) = id else { continue }; // notification
        // Follow a language change made in hibernut while we're running.
        if let Ok(cfg) = crate::config::Config::load_or_init(&engine.paths) {
            i18n::set(&cfg.language);
        }
        let result: Result<Value> = match method {
            "initialize" => Ok(json!({
                "protocolVersion": params["protocolVersion"].as_str().unwrap_or(PROTOCOL),
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "hibernut", "version": env!("CARGO_PKG_VERSION")},
                "instructions": s(
                    "hibernut 保存着用户过去的 AI 编程会话（Claude Code、Codex、Antigravity）的备份。\
                     用 search_sessions 找相关会话，用 read_session 读其中一个。\
                     restore_session / archive_sessions 只会创建请求，需要用户在 hibernut 里确认。",
                    "hibernut keeps backups of the user's past AI coding sessions (Claude Code, Codex, Antigravity). \
                     Use search_sessions to find relevant sessions, read_session to read one. \
                     restore_session / archive_sessions only create a request the user must approve in hibernut."
                )
            })),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({"tools": tools()})),
            "tools/call" => {
                if !engine.cfg.ai.enabled {
                    Ok(tool_text(s("AI 访问已在 hibernut 设置里关闭。", "AI access is turned off in hibernut's settings."), true))
                } else {
                    if now_ms() - scanned_at > 5 * 60_000 {
                        let _ = engine.scan(&no_progress);
                        scanned_at = now_ms();
                    }
                    let name = params["name"].as_str().unwrap_or("");
                    let args = params.get("arguments").cloned().unwrap_or(json!({}));
                    match call(&mut engine, name, &args) {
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
            "name": "search_sessions",
            "description": s(
                "按关键词搜索用户过去的 AI 编程会话（Claude Code、Codex、Antigravity），包括已收起的和其他电脑上的。返回 id、标题、项目、日期和匹配片段。",
                "Search the user's past AI coding sessions (Claude Code, Codex, Antigravity) by keyword, including hibernating ones and ones from other computers. Returns id, title, project, date and a matching snippet."
            ),
            "inputSchema": {"type": "object", "properties": {
                "query": {"type": "string", "description": s("在标题和对话内容里查找的词。留空则列出最近的会话。", "Words to look for in titles and conversation text. Empty lists recent sessions.")},
                "agent": {"type": "string", "enum": ["claude", "codex", "agy"]},
                "project": {"type": "string", "description": s("只看项目路径包含这段文字的会话。", "Only sessions whose project path contains this.")},
                "since_days": {"type": "integer", "description": s("只看最近 N 天内有活动的会话。", "Only sessions active in the last N days.")},
                "limit": {"type": "integer", "default": 10}
            }}
        },
        {
            "name": "read_session",
            "description": s(
                "以 Markdown 读取一个会话的对话（密钥已遮盖）。已收起的会话也能读。长会话用 offset/limit 分页。",
                "Read one session's conversation as markdown (secrets masked). Works for hibernating sessions too. Use offset/limit to page through long sessions."
            ),
            "inputSchema": {"type": "object", "required": ["id"], "properties": {
                "id": {"type": "string", "description": s("会话 id 或它的前 8 位以上。", "Session id or its first 8+ characters.")},
                "include_tools": {"type": "boolean", "default": false, "description": s("包含工具调用和输出。", "Include tool calls and outputs.")},
                "offset": {"type": "integer", "default": 0, "description": s("跳过这么多轮。", "Skip this many turns.")},
                "limit": {"type": "integer", "default": 60, "description": s("最多返回多少轮。", "Max turns to return.")}
            }}
        },
        {
            "name": "session_stats",
            "description": s(
                "使用统计：按工具、月份、模型和项目统计的会话数，磁盘占用和备份。",
                "Usage statistics: sessions per tool, per month, per model and per project, disk use and backups."
            ),
            "inputSchema": {"type": "object", "properties": {}}
        },
        {
            "name": "restore_session",
            "description": s(
                "请求把已收起（或其他电脑上）的会话放回来，以便继续对话。会创建一个需要用户在 hibernut 里确认的请求；返回请求 id，可用 check_request 查看。",
                "Ask to wake a hibernating (or other-computer) session so it can be resumed. Creates a request the user approves in hibernut; returns a request id to check with check_request."
            ),
            "inputSchema": {"type": "object", "required": ["id"], "properties": {
                "id": {"type": "string"},
                "as_new": {"type": "boolean", "default": false, "description": s("另存为新会话，而不是用原来的 id。", "Save as a new session instead of the original id.")},
                "project_dir": {"type": "string", "description": s("项目在这台电脑上的位置（如果不一样）。", "Where the project lives on this computer, if different.")}
            }}
        },
        {
            "name": "archive_sessions",
            "description": s(
                "请求收起一段时间没打开的会话（压缩后留在本机，省出磁盘空间，随时可以放回）。会创建一个需要用户在 hibernut 里确认的请求。",
                "Ask to hibernate sessions not opened for a while (compressed and kept on this computer to free disk space; can be woken anytime). Creates a request the user approves in hibernut."
            ),
            "inputSchema": {"type": "object", "properties": {
                "older_than_days": {"type": "integer", "default": 7},
                "ids": {"type": "array", "items": {"type": "string"}, "description": s("指定要收起的会话，而不是所有旧会话。", "Specific sessions instead of all old ones.")}
            }}
        },
        {
            "name": "check_request",
            "description": s(
                "查看用户是否同意了放回 / 收起请求，以及结果。",
                "Check whether the user approved a wake/hibernate request, and its result."
            ),
            "inputSchema": {"type": "object", "required": ["request_id"], "properties": {"request_id": {"type": "string"}}}
        }
    ])
}

pub fn call(engine: &mut Engine, name: &str, a: &Value) -> Result<String> {
    match name {
        "search_sessions" => search(engine, a),
        "read_session" => read(engine, a),
        "session_stats" => stats(engine),
        "restore_session" => {
            let row = engine.resolve(a["id"].as_str().context(s("缺少 id", "Missing id"))?)?;
            if row.state == State::Local && !a["as_new"].as_bool().unwrap_or(false) {
                return Ok(crate::t!("会话 {} 已经在这台电脑上，不需要放回。", "Session {} is already on this computer; nothing to wake.", row.session_id));
            }
            let payload = json!({"key": row.key, "as_new": a["as_new"], "project_dir": a["project_dir"]});
            let summary = crate::t!("放回会话「{}」（{}）", "Wake session \"{}\" ({})", row.meta.title, row.agent.name());
            new_request(engine, "restore", &payload, &summary)
        }
        "archive_sessions" => {
            let keys: Vec<String> = match a["ids"].as_array() {
                Some(ids) if !ids.is_empty() => {
                    ids.iter().filter_map(|v| v.as_str()).map(|i| engine.resolve(i).map(|r| r.key)).collect::<Result<_>>()?
                }
                _ => {
                    let days = a["older_than_days"].as_i64().unwrap_or(7).max(1);
                    engine.archive_candidates(days * 86_400_000)?.into_iter().map(|r| r.key).collect()
                }
            };
            if keys.is_empty() {
                return Ok(s("没有可以收起的会话。", "No sessions to hibernate.").into());
            }
            let bytes: u64 = keys.iter().filter_map(|k| engine.index.session(k).ok().flatten()).map(|r| r.size).sum();
            let summary = crate::t!("收起 {} 个会话，本机约省 {}", "Hibernate {} sessions, saving about {} here", keys.len(), human_bytes(bytes));
            new_request(engine, "archive", &json!({"keys": keys}), &summary)
        }
        "check_request" => {
            let id = a["request_id"].as_str().context(s("缺少 request_id", "Missing request_id"))?;
            let r = engine.index.request(id)?.context(s("找不到这个请求", "No such request"))?;
            Ok(match r.status.as_str() {
                "pending" => crate::t!("请求 {} 还在等用户确认：{}", "Request {} is waiting for the user to approve: {}", r.id, r.summary),
                "approved" => crate::t!("用户已同意，已完成。{}", "The user approved it, and it's done. {}", r.result),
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
        "Created request {id}: {summary}.\nThe user needs to approve it in hibernut (the web page will ask, or run `hibernut approve {id}`). Then use check_request to see the result."
    ))
}

/// Carry out an approved request.
pub fn execute_request(engine: &mut Engine, id: &str) -> Result<String> {
    let r = engine.index.request(id)?.context(s("找不到这个请求", "No such request"))?;
    anyhow::ensure!(r.status == "pending", "{}", crate::t!("这个请求已经处理过了（{}）", "This request was already handled ({})", r.status));
    let p: Value = serde_json::from_str(&r.payload)?;
    let res: Result<String> = match r.kind.as_str() {
        "restore" => {
            let key = p["key"].as_str().context("bad payload")?;
            let row = engine.index.session(key)?.context(s("找不到会话", "Session not found"))?;
            let map = p["project_dir"].as_str().filter(|s| !s.is_empty()).map(|d| (row.meta.project.clone(), d.to_string()));
            let opts = RestoreOpts { as_new: p["as_new"].as_bool().unwrap_or(false), map, ..Default::default() };
            engine.restore(key, &opts).map(|rep| {
                let mut s = crate::t!("已放回 {} 个文件。", "Woke {} files.", rep.files);
                if let Some(cmd) = rep.resume {
                    s.push_str(&crate::t!(" 继续对话：{cmd}", " Resume with: {cmd}"));
                }
                s
            })
        }
        "archive" => {
            let keys: Vec<String> = serde_json::from_value(p["keys"].clone())?;
            engine.archive(&keys, crate::engine::ArchiveMode::Keep, false, &no_progress).map(|rep| {
                let mut s = crate::t!("已收起 {} 个会话，本机省出 {}。", "Hibernated {} sessions, freed {} here.", rep.archived.len(), human_bytes(rep.freed));
                if !rep.skipped_in_use.is_empty() {
                    s.push_str(&crate::t!(" {} 个正在使用，先跳过了。", " Skipped {} in use.", rep.skipped_in_use.len()));
                }
                if let Some((_, why)) = rep.skipped_other.first() {
                    s.push_str(&crate::t!(" {} 个没收起：{why}", " {} not hibernated: {why}", rep.skipped_other.len()));
                }
                s
            })
        }
        k => Err(anyhow::anyhow!("{}", crate::t!("未知请求类型 {k}", "Unknown request type {k}"))),
    };
    match res {
        Ok(s) => {
            engine.index.set_request(&r.id, "approved", &s)?;
            Ok(s)
        }
        Err(e) => {
            engine.index.set_request(&r.id, "failed", &format!("{e:#}"))?;
            Err(e)
        }
    }
}

fn search(engine: &Engine, a: &Value) -> Result<String> {
    let q = a["query"].as_str().unwrap_or("").to_string();
    let limit = a["limit"].as_u64().unwrap_or(10).clamp(1, 50) as usize;
    let f = Filter {
        agent: a["agent"].as_str().and_then(AgentKind::parse),
        query: if q.trim().is_empty() { None } else { Some(q.clone()) },
        limit: Some(limit * 3),
        ..Default::default()
    };
    let (rows, total) = engine.index.list_sessions(&f)?;
    let since = a["since_days"].as_i64().map(|d| now_ms() - d * 86_400_000);
    let project = a["project"].as_str().map(|s| s.to_lowercase());
    let mut out = String::new();
    let mut n = 0;
    for r in rows {
        if since.map(|s| r.mtime < s).unwrap_or(false) {
            continue;
        }
        if let Some(p) = &project {
            if !r.meta.project.to_lowercase().contains(p) {
                continue;
            }
        }
        n += 1;
        if n > limit {
            break;
        }
        let when = chrono::DateTime::from_timestamp_millis(r.mtime).map(|t| t.format("%Y-%m-%d").to_string()).unwrap_or_default();
        out.push_str(&format!(
            "- id: {}\n  title: {}\n  tool: {} · {} · {} {} · {}\n  project: {}\n  where: {}\n",
            r.session_id,
            r.meta.title,
            r.agent.name(),
            when,
            r.meta.turns,
            s("轮", "turns"),
            r.state.label(),
            r.meta.project,
            engine.device_label(&r.device)
        ));
        if !q.is_empty() {
            let snip = engine.index.snippet(&r.key, &q)?;
            if !snip.is_empty() {
                out.push_str(&format!("  match: …{}…\n", crate::redact::mask(&snip)));
            }
        }
    }
    if n == 0 {
        return Ok(s("没有找到匹配的会话。", "No matching sessions.").into());
    }
    Ok(crate::t!("找到 {total} 个会话，显示前 {}：\n{out}", "Found {total} sessions, showing the first {}:\n{out}", n.min(limit)))
}

fn read(engine: &Engine, a: &Value) -> Result<String> {
    let row = engine.resolve(a["id"].as_str().context(s("缺少 id", "Missing id"))?)?;
    let (row, turns) = engine.transcript(&row.key, None)?;
    let include_tools = a["include_tools"].as_bool().unwrap_or(false);
    let offset = a["offset"].as_u64().unwrap_or(0) as usize;
    let limit = a["limit"].as_u64().unwrap_or(60).clamp(1, 400) as usize;
    let kept: Vec<_> = turns.into_iter().filter(|t| include_tools || t.role != Role::Tool).collect();
    let total = kept.len();
    let page: Vec<_> = kept.into_iter().skip(offset).take(limit).collect();
    let mut md = crate::transcript::to_markdown(&row.meta.title, &page, RenderOpts { tools: include_tools, clip: 4000 });
    md = crate::redact::strip_blobs(&md);
    if engine.cfg.ai.mask_secrets {
        md = crate::redact::mask(&md);
    }
    const MAX: usize = 60_000;
    if md.len() > MAX {
        let mut cut = MAX;
        while !md.is_char_boundary(cut) {
            cut -= 1;
        }
        md.truncate(cut);
        md.push_str(s("\n\n…（内容过长已截断，请用更小的 limit 分页读取）", "\n\n…(cut off because it's too long; page through with a smaller limit)"));
    }
    let header = crate::t!(
        "会话 {} · {} · 项目 {} · 模型 {} · 第 {}-{} 轮，共 {} 轮\n\n",
        "session {} · {} · project {} · model {} · turns {}-{} of {}\n\n",
        row.session_id,
        row.agent.name(),
        row.meta.project,
        row.meta.model,
        offset + 1,
        (offset + page.len()).min(total),
        total
    );
    Ok(header + &md)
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
        "{} 个会话 · 原始大小 {} · 本机占用 {} · 备份 {}（压缩 {:.1} 倍）· 已收起 {} · {} 台电脑\n\n",
        "{} sessions · original size {} · on this computer {} · backups {} (compressed {:.1}x) · hibernating {} · {} computers\n\n",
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

/// Register hibernut with AI tools' MCP config.
pub fn install(targets: &[String], dry_run: bool) -> Result<Vec<String>> {
    let exe = std::env::current_exe()?.to_string_lossy().to_string();
    let mut done = vec![];
    for t in targets {
        match AgentKind::parse(t) {
            Some(AgentKind::Claude) => {
                let cmd = format!("claude mcp add --scope user hibernut -- {} mcp", agents::shell_quote(&exe));
                if dry_run {
                    done.push(crate::t!("会运行：{cmd}", "Would run: {cmd}"));
                    continue;
                }
                let st = std::process::Command::new("claude")
                    .args(["mcp", "add", "--scope", "user", "hibernut", "--", &exe, "mcp"])
                    .status();
                match st {
                    Ok(st) if st.success() => done.push(s("Claude Code：已添加", "Claude Code: added").into()),
                    _ => done.push(crate::t!("Claude Code：没能自动添加，请手动运行\n  {cmd}", "Claude Code: couldn't add it automatically; run this yourself\n  {cmd}")),
                }
            }
            Some(AgentKind::Codex) => {
                let dir = std::env::var_os("CODEX_HOME").map(std::path::PathBuf::from).unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join(".codex"));
                let file = dir.join("config.toml");
                let block = format!("\n[mcp_servers.hibernut]\ncommand = {}\nargs = [\"mcp\"]\n", toml_str(&exe));
                let existing = std::fs::read_to_string(&file).unwrap_or_default();
                if existing.contains("[mcp_servers.hibernut]") {
                    done.push(s("Codex：已经添加过", "Codex: already added").into());
                } else if dry_run {
                    done.push(crate::t!("会在 {} 末尾加上：{block}", "Would append to {}:{block}", file.display()));
                } else {
                    std::fs::create_dir_all(&dir)?;
                    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&file)?;
                    f.write_all(block.as_bytes())?;
                    done.push(crate::t!("Codex：已写入 {}", "Codex: written to {}", file.display()));
                }
            }
            Some(AgentKind::Agy) => {
                done.push(crate::t!(
                    "Antigravity：在 MCP 设置里加入\n  {{\"mcpServers\": {{\"hibernut\": {{\"command\": {}, \"args\": [\"mcp\"]}}}}}}",
                    "Antigravity: add this to its MCP settings\n  {{\"mcpServers\": {{\"hibernut\": {{\"command\": {}, \"args\": [\"mcp\"]}}}}}}",
                    serde_json::to_string(&exe)?
                ));
            }
            None => done.push(crate::t!("不认识的工具：{t}（可选 claude / codex / agy）", "Unknown tool: {t} (choose claude / codex / agy)")),
        }
    }
    Ok(done)
}

fn toml_str(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}
