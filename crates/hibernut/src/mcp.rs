//! MCP server (stdio, JSON-RPC 2.0) so an AI assistant can search and read
//! your past sessions. Reading is direct; anything that changes files
//! (restore, archive) becomes a request you approve in hibernut first.

use crate::agents::{self, AgentKind};
use crate::crypto::KeyError;
use crate::engine::{no_progress, ArchiveSelect, Engine, PathGone, RestoreOpts};
use crate::i18n::{self, s};
use crate::index::{Filter, SessionRow, State};
use crate::recall::RecallHit;
use crate::transcript::{to_markdown, RenderOpts, Role, Turn};
use crate::util::{days_ms, human_bytes, now_ms};
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::io::{BufRead, Write};
use std::time::{Duration, Instant};

/// The versions whose rules this server follows, the newest first.
const PROTOCOLS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

pub fn serve() -> Result<()> {
    let mut engine = Engine::open()?;
    let stdin = std::io::stdin();
    let mut out = std::io::stdout();
    let mut next_scan = Instant::now();
    let invalid = json!({"jsonrpc":"2.0","id":null,"error":{"code":-32600,"message":"Invalid Request"}});
    for line in stdin.lock().split(b'\n') {
        // Bytes, not text: a line that isn't UTF-8 gets an error, it doesn't end the server.
        let line = line?;
        if line.trim_ascii().is_empty() {
            continue;
        }
        let reply = match serde_json::from_slice(&line) {
            // 2025-03-26 allows several requests in one line.
            Ok(Value::Array(all)) if !all.is_empty() => {
                let replies: Vec<Value> = all.iter().filter_map(|m| if m.is_object() { answer(&mut engine, &mut next_scan, m) } else { Some(invalid.clone()) }).collect();
                Some(replies).filter(|r| !r.is_empty()).map(Value::from)
            }
            Ok(msg @ Value::Object(_)) => answer(&mut engine, &mut next_scan, &msg),
            Ok(_) => Some(invalid.clone()),
            Err(e) => Some(json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":e.to_string()}})),
        };
        if let Some(reply) = reply {
            write_msg(&mut out, &reply)?;
        }
    }
    Ok(())
}

/// The answer to one message, none to a notification.
fn answer(engine: &mut Engine, next_scan: &mut Instant, msg: &Value) -> Option<Value> {
    let id = msg.get("id")?;
    let method = msg["method"].as_str().unwrap_or("");
    let params = &msg["params"];
    // Follow changes made in hibernut while we're running.
    let _ = engine.reload();
    i18n::set(&engine.cfg.language);
    let result = match method {
        "initialize" => {
            let asked = params["protocolVersion"].as_str();
            json!({
                "protocolVersion": PROTOCOLS.iter().find(|v| asked == Some(v)).unwrap_or(&PROTOCOLS[0]),
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "hibernut", "version": env!("CARGO_PKG_VERSION")},
                "instructions": s(
                    "hibernut 保存并索引了用户过去的 AI 编程会话（Claude Code、Codex、Antigravity，包括活跃与已归档会话）。\
                     想知道以前为什么这样决定、某个报错当时怎么解决的，先用 recall_sessions：它返回原话片段（密码和密钥已隐藏）、前后片段和出处，中英文和代码都能搜。\
                     要看更多上下文，用返回的 session_id 和消息编号（messages）调用 read_session；只想列出会话用 search_sessions。\
                     restore_session 和 archive_sessions 只会发起请求，需要用户在 hibernut 里确认。",
                    "hibernut keeps and indexes the user's past AI coding sessions (Claude Code, Codex, Antigravity, including archived sessions). \
                     To find out why something was decided or how an error was fixed, start with recall_sessions: it returns verbatim passages (passwords and keys masked), what was said around them, and where they are from. Chinese, English, and code all work. \
                     For more context, pass the returned session_id and message numbers to read_session. To list sessions, use search_sessions. \
                     restore_session and archive_sessions only create requests that the user must approve in hibernut."
                )
            })
        }
        "ping" => json!({}),
        "tools/list" => json!({"tools": tools()}),
        "tools/call" => {
            let fresh = engine.cfg.ai.enabled && Instant::now() >= *next_scan;
            if fresh {
                let began = Instant::now();
                let _ = engine.scan(&no_progress);
                // A large library takes longer, so it's looked at less often.
                *next_scan = Instant::now() + (began.elapsed() * 30).clamp(Duration::from_secs(10), Duration::from_secs(300));
            }
            let name = params["name"].as_str().unwrap_or("");
            match engine.with_whole_index(|e| run(e, name, &params["arguments"], fresh)) {
                Ok(text) => tool_text(&text, false),
                Err(e) => tool_text(&format!("{e:#}"), true),
            }
        }
        _ => return Some(json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":format!("method not found: {method}")}})),
    };
    Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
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
    let agent = json!({"type": "string", "enum": ["claude", "codex", "agy"], "description": s("只看一个工具：claude（Claude Code）、codex 或 agy（Antigravity）。", "Only sessions of one tool: claude (Claude Code), codex, or agy (Antigravity).")});
    let project = json!({"type": "string", "description": s("只看项目路径包含这段文字的会话。", "Only sessions whose project path contains this text.")});
    let mut tools = json!([
        {
            "name": "recall_sessions",
            "description": s(
                "按意思或关键词，从过去的 AI 编程会话（Claude Code、Codex、Antigravity，包括已归档的）里找出原话片段。想知道以前为什么这样决定、报错怎么解决的、当时怎么配置的，先用它。只需要匹配部分词；按意思搜索要用户启用语义搜索（结果里的 mode: hybrid），否则只按词匹配（bm25）。每个片段附带前后片段和出处：session_id、agent、title、project、date、messages（消息编号），可以接着用 read_session 读原文。密码和密钥显示为 ***。最多返回约 8000 token：先放匹配的片段，再放相邻片段，并说明省略了多少。",
                "Find verbatim passages in past AI coding sessions (Claude Code, Codex, Antigravity, including archived ones), by meaning or by keyword. Start here to learn why something was decided, how an error was fixed, or how something was set up. Passages with only some of the words match too. Searching by meaning needs semantic search, which the user can enable (`mode: hybrid` in the result); otherwise it goes by words (`bm25`). Each passage comes with its neighbors and where it is from: session_id, agent, title, project, date, and messages (message numbers), to read on with read_session. Passwords and keys show as ***. Returns about 8,000 tokens at most: matches first, then neighbors, and it says how much was left out."
            ),
            "inputSchema": {"type": "object", "required": ["query"], "properties": {
                "query": {"type": "string", "description": s("要找的问题、决策、报错信息或代码标识符，中英文都可以。", "A question, decision, error message, or code identifier, in Chinese or English.")},
                "agent": agent,
                "project": project,
                "since_days": {"type": "integer", "description": s("只看最近 N 天说过的内容，至少为 1。", "Only passages from the last N days, 1 or more.")},
                "limit": {"type": "integer", "default": 8, "description": s("最多返回多少个匹配片段（1-30）。", "Max matching passages to return (1-30).")},
                "neighbors": {"type": "integer", "default": 1, "description": s("每个匹配片段前后各带几个相邻片段（0-3）。", "How many passages to add before and after each match (0-3).")}
            }}
        },
        {
            "name": "search_sessions",
            "description": s(
                "列出过去的 AI 编程会话（Claude Code、Codex、Antigravity，包括已归档的和其他电脑上的），最近用过的在前。可以按关键词和项目筛选，不带参数则列出最近的会话。返回 id、标题、工具、最后活动日期、轮数、状态、项目、所在电脑，搜索时还有一段匹配的文字。想找具体内容，用 recall_sessions。",
                "List past AI coding sessions (Claude Code, Codex, Antigravity, including archived ones and those from other computers), the most recently active first. Filter them by keywords or project, or pass nothing for the latest ones. Returns id, title, tool, date of last activity, turns, state, project, and computer, plus a matching snippet for a search. To find what was said, use recall_sessions."
            ),
            "inputSchema": {"type": "object", "properties": {
                "query": {"type": "string", "description": s("要在标题、项目路径和对话中搜索的关键词，每个词都要出现；用英文双引号括起来的内容按原文匹配。留空则列出最近的会话。", "Keywords to look for in titles, project paths, and conversations. Every word must be there; put an exact phrase in double quotes. Leave empty to list recent sessions.")},
                "agent": agent,
                "project": project,
                "since_days": {"type": "integer", "description": s("只看最近 N 天内有活动的会话，至少为 1。", "Only sessions active in the last N days, 1 or more.")},
                "limit": {"type": "integer", "default": 10, "description": s("最多列出多少个会话（1-50）。", "Max sessions to list (1-50).")}
            }}
        },
        {
            "name": "read_session",
            "description": s(
                "以 Markdown 读取一个会话的对话，已归档的也能读，密码和密钥显示为 ***。每次最多返回约 8000 token，从开头或 offset 之后读起。后面还有消息时，开头会写 next: offset=N，把它传回来继续读。单条消息超过 4000 字符时只显示开头，并在末尾写明还有多少字符，以及用哪个 offset 和 from 接着读。last 可直接读结尾。",
                "Read one session's conversation as Markdown, also if it is archived; passwords and keys show as ***. Returns about 8,000 tokens at most, from the beginning or from `offset`. If more messages follow, the top says `next: offset=N`: pass that to go on. Of a message over 4,000 characters only the beginning is shown. It ends with how many characters are left and which `offset` and `from` to pass to read on in it. Use `last` to read the end of the session."
            ),
            "inputSchema": {"type": "object", "required": ["id"], "properties": {
                "id": {"type": "string", "description": s("recall_sessions 或 search_sessions 返回的会话 id。只写开头也可以，只要能确定是哪个会话。", "Session id from recall_sessions or search_sessions. Its beginning is enough if no other session starts the same.")},
                "include_tools": {"type": "boolean", "default": false, "description": s("包含工具调用和输出（较长的有删节）。", "Include tool calls and outputs (long ones are shortened).")},
                "offset": {"type": "integer", "default": 0, "description": s("跳过前面这么多条消息（工具调用也计数，不论是否显示）。消息编号从 1 开始，与 recall_sessions 返回的 messages 一致：从第 N 条读起用 N-1。", "Skip this many messages (tool calls count, shown or not). Messages are numbered from 1, the same as `messages` in recall_sessions: to start at number N, pass N-1.")},
                "from": {"type": "integer", "description": s("在 offset 之后的第一条消息里，从第几个字符接着读（从 0 数起）。这样每次能读到一条长消息的更多内容；传 0 就从它的开头读。不能和 last 一起用。", "Read on in the first message after `offset`, from this character (counted from 0). This also shows more of a long message at a time; pass 0 to read it from its beginning. Not together with `last`.")},
                "limit": {"type": "integer", "default": 60, "description": s("最多返回多少条消息（1-400）。", "Max messages to return (1-400).")},
                "last": {"type": "integer", "description": s("只读最后 N 条消息（1-400），代替 offset 和 limit。", "Read only the last N messages (1-400), instead of offset and limit.")}
            }}
        },
        {
            "name": "session_stats",
            "description": s(
                "会话统计：按工具、月份（最近 12 个有会话的月份）、模型和项目统计会话数，以及磁盘占用和备份大小。不含 token 用量和费用，那些请用户在 hibernut 的「用量」页查看。",
                "How many sessions there are, by tool, month (the latest 12 that have any), model, and project, plus disk space and backup size. Doesn't cover tokens or cost: the user can see those under Usage in hibernut."
            ),
            "inputSchema": {"type": "object", "properties": {}}
        },
        {
            "name": "restore_session",
            "description": s(
                "请求把已归档或其他电脑上的会话恢复到原来的工具里，以便继续对话。只想看内容不用恢复，read_session 能直接读。需要用户在 hibernut 里确认；用返回的请求 id 调用 check_request，可以查看结果和继续对话的命令。",
                "Request to put an archived session (or one from another computer) back into its tool, so that it can be continued. Not needed just to read it: read_session does that. Creates a request to approve in hibernut and returns its id. check_request then gives the result and the command to continue."
            ),
            "inputSchema": {"type": "object", "required": ["id"], "properties": {
                "id": {"type": "string", "description": s("recall_sessions 或 search_sessions 返回的会话 id。", "Session id from recall_sessions or search_sessions.")},
                "as_new": {"type": "boolean", "default": false, "description": s("另存为新会话，不复用原来的 id。Antigravity 的会话不支持。", "Save as a new session instead of reusing the original id. Not possible for Antigravity.")},
                "project_dir": {"type": "string", "description": s("项目文件夹现在在这台电脑上的完整路径。只有位置变了才需要，文件夹必须存在。", "Full path of the project folder on this computer. Only needed if it moved. The folder has to exist.")}
            }}
        },
        {
            "name": "archive_sessions",
            "description": s(
                "请求归档旧会话：压缩加密后移出原来的工具，存到用户的备份位置，没有备份位置就留在本机。之后仍然可以搜索、阅读和恢复。需要用户在 hibernut 里确认，用返回的请求 id 调用 check_request 查看结果。",
                "Request to archive old sessions: they are compressed, encrypted, and moved out of their tool, to the user's backup location or, without one, to a folder on this computer. They can still be searched, read, and restored. Creates a request the user must approve in hibernut, and returns its id for check_request."
            ),
            "inputSchema": {"type": "object", "properties": {
                "older_than_days": {"type": "integer", "description": s("多少天没修改才算旧，至少为 1。默认按 hibernut 的设置。给了 ids 时不起作用。", "How many days without changes count as old, 1 or more. Default: hibernut's setting. Has no effect with ids.")},
                "ids": {"type": "array", "items": {"type": "string"}, "description": s("只归档这些会话（search_sessions 返回的 id），而不是所有旧会话。", "Only these sessions (ids from search_sessions) instead of all old ones.")}
            }}
        },
        {
            "name": "check_request",
            "description": s(
                "查看用户是否同意了恢复或归档请求，以及结果。",
                "Check whether the user approved a restore or archive request, and view the result."
            ),
            "inputSchema": {"type": "object", "required": ["request_id"], "properties": {"request_id": {"type": "string", "description": s("restore_session 或 archive_sessions 返回的请求 id。", "The request id that restore_session or archive_sessions returned.")}}}
        }
    ]);
    for t in tools.as_array_mut().into_iter().flatten() {
        let asks = asks_first(t);
        t["annotations"] = json!({"readOnlyHint": !asks, "destructiveHint": false, "openWorldHint": false});
        t["inputSchema"]["additionalProperties"] = json!(false);
    }
    tools
}

/// A session in a sentence. Long enough to tell which one it is.
fn called(title: &str) -> String {
    crate::redact::one_line(&crate::redact::mask(title), 60)
}

pub fn call(engine: &mut Engine, name: &str, a: &Value) -> Result<String> {
    run(engine, name, a, false)
}

/// `fresh`: the sessions were looked at just now. If not, and nothing matches,
/// they are before saying so.
fn run(engine: &mut Engine, name: &str, a: &Value, fresh: bool) -> Result<String> {
    anyhow::ensure!(engine.cfg.ai.enabled, access_off());
    check_names(name, a)?;
    match name {
        "recall_sessions" => recall_sessions(engine, a, fresh),
        "search_sessions" => search(engine, a, fresh),
        "read_session" => read(engine, a, fresh),
        "session_stats" => stats(engine),
        "restore_session" => {
            let row = session(engine, a, fresh)?;
            let as_new = yes(a, "as_new")?;
            if row.state == State::Local && !as_new {
                return Ok(crate::t!("会话 {} 已经在这台电脑上，不需要恢复。", "Session {} is already on this computer, so there is nothing to restore.", row.session_id));
            }
            let project_dir = text(a, "project_dir")?.map(|d| if d.starts_with('~') { crate::cli::folder_arg(&d) } else { Ok(d) }).transpose()?;
            // The user should only be asked for what can work.
            let opts = RestoreOpts { as_new, project_dir: project_dir.clone(), dry_run: true, ..Default::default() };
            engine.restore(&row.key, &opts).map_err(|e| anyhow::anyhow!(for_ai(&e)))?;
            let payload = json!({"key": row.key, "as_new": as_new, "project_dir": project_dir});
            let summary = crate::t!("恢复会话「{}」（{}）", "Restore session \"{}\" ({})", called(&row.meta.title), row.agent.name());
            new_request(engine, "restore", &payload, &summary)
        }
        "archive_sessions" => {
            let given = strings(a, "ids")?;
            let older = at_least(a, "older_than_days", 1)?;
            let ids = Some(&given).filter(|ids| !ids.is_empty());
            let mut keys: Vec<String> = vec![];
            match ids {
                Some(ids) => {
                    for id in ids {
                        let key = find(engine, id, fresh)?.key;
                        if !keys.contains(&key) {
                            keys.push(key);
                        }
                    }
                }
                None => {
                    let idle = older.map_or(engine.default_idle_ms(), days_ms);
                    keys = engine.select_archive(&ArchiveSelect { idle_ms: Some(idle), ..Default::default() })?.keys();
                }
            }
            // The user should only be asked for what can work.
            let plan = engine.archive_scanned(&keys, engine.effective_put_away_mode(), true, &no_progress)?;
            let left: Vec<_> = plan.not_archived().filter(|_| ids.is_some()).map(|i| format!("\n- {} {}: {}", i.id, called(&i.title), i.reason)).collect();
            let left = if left.is_empty() { String::new() } else { crate::t!("\n不能归档：{}", "\nCan't be archived: {}", left.concat()) };
            let keys = plan.archived;
            if keys.is_empty() {
                return Ok(s("没有可以归档的会话。", "No sessions to archive.").to_string() + &left);
            }
            let rows: Vec<_> = keys.iter().filter_map(|k| engine.index.session(k).ok().flatten()).collect();
            let bytes: u64 = rows.iter().map(|r| r.size).sum();
            // Whoever approves it has to see which ones it is about.
            let mut names: Vec<_> = rows.iter().take(3).map(|r| format!("{}{}{}", s("「", "\""), called(&r.meta.title), s("」", "\""))).collect();
            if rows.len() > names.len() {
                names.push(crate::t!("另外 {} 个", "and {} more", rows.len() - names.len()));
            }
            let summary = crate::t!("归档 {} 个会话，共 {}：{}", "Archive {} session(s), {} in total: {}", keys.len(), human_bytes(bytes), names.join(s("、", ", ")));
            Ok(new_request(engine, "archive", &json!({"keys": keys, "named": ids.is_some()}), &summary)? + &left)
        }
        "check_request" => {
            let id = text(a, "request_id")?.context(s("缺少 request_id", "Missing request_id"))?;
            let r = engine.index.request(&id)?.context(s("找不到这个请求", "No such request"))?;
            Ok(match r.status.as_str() {
                "pending" => crate::t!("请求 {} 还在等用户确认：{}", "Request {} is waiting for user approval: {}", r.id, r.summary),
                "approved" => crate::t!("用户已同意并完成。{}", "Approved and done. {}", r.result),
                "denied" => s("用户拒绝了这个请求。", "The user declined this request.").to_string(),
                "failed" => crate::t!("用户已同意，但执行失败：{}\n要再试一次，请重新发起请求。", "Approved, but it failed: {}\nTo try again, make a new request.", r.result),
                s => s.to_string(),
            })
        }
        _ => anyhow::bail!("{}", crate::t!("未知工具：{name}", "Unknown tool: {name}")),
    }
}

pub fn access_off() -> &'static str {
    s("用户在 hibernut 设置里关闭了 AI 访问。只有用户本人能重新开启：在 hibernut 窗口里，或者在新开的终端里运行 `hibernut settings ai on`。", "The user has turned AI access off in hibernut's settings. Only the user can turn it on again: in the hibernut window, or with `hibernut settings ai on` in a terminal they newly open.")
}

fn new_request(engine: &Engine, kind: &str, payload: &Value, summary: &str) -> Result<String> {
    let id = uuid::Uuid::new_v4().simple().to_string()[..8].to_string();
    engine.index.add_request(&id, kind, &payload.to_string(), summary)?;
    Ok(crate::t!(
        "已创建请求 {id}：{summary}。\n只有用户本人能确认：在 hibernut 窗口里，或在自己的终端里运行 `hibernut approve {id}`。请告诉用户，不要替用户确认。之后可以用 check_request 查看结果。",
        "Created request {id}: {summary}.\nOnly the user can approve it: in the hibernut window, or with `hibernut approve {id}` in their own terminal. Tell them, and don't do it for them. Then call check_request for the result."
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

/// Arguments nobody knows are refused: a filter that is only misspelled would
/// otherwise be no filter at all.
fn check_names(tool: &str, a: &Value) -> Result<()> {
    let tools = tools();
    let Some(t) = tools.as_array().into_iter().flatten().find(|t| t["name"] == tool) else { return Ok(()) };
    anyhow::ensure!(a.is_object() || a.is_null(), "{}", s("arguments 应该是 JSON 对象", "arguments must be a JSON object"));
    let known = t["inputSchema"]["properties"].as_object().context("schema")?;
    if let Some(name) = a.as_object().into_iter().flat_map(|a| a.keys()).find(|k| !known.contains_key(*k)) {
        let known = known.keys().cloned().collect::<Vec<_>>().join(", ");
        let known = if known.is_empty() { s("没有参数", "none").to_string() } else { known };
        anyhow::bail!("{}", crate::t!("{tool} 没有参数 {name}（可用：{known}）", "{tool} has no argument {name} (it takes: {known})"));
    }
    Ok(())
}

/// A text, None if it is left out or empty.
fn text(a: &Value, name: &str) -> Result<Option<String>> {
    match &a[name] {
        Value::Null => Ok(None),
        Value::String(t) => Ok(Some(t.trim().to_string()).filter(|t| !t.is_empty())),
        _ => anyhow::bail!("{}", crate::t!("{name} 应该是一个字符串", "{name} must be a single string")),
    }
}

/// Yes or no, also if it was sent as text. No if left out.
fn yes(a: &Value, name: &str) -> Result<bool> {
    match &a[name] {
        Value::Null => Ok(false),
        Value::Bool(b) => Ok(*b),
        Value::String(t) if t == "true" || t == "false" => Ok(t == "true"),
        _ => anyhow::bail!("{}", crate::t!("{name} 应该是 true 或 false", "{name} must be true or false")),
    }
}

/// The session an id stands for.
fn find(engine: &mut Engine, id: &str, fresh: bool) -> Result<SessionRow> {
    if fresh { engine.resolve(id) } else { engine.resolve_new(id, &no_progress) }
}

fn session(engine: &mut Engine, a: &Value, fresh: bool) -> Result<SessionRow> {
    find(engine, &text(a, "id")?.context(s("缺少 id", "Missing id"))?, fresh)
}

/// `whole`, refusing less than `min`.
fn at_least(a: &Value, name: &str, min: i64) -> Result<Option<i64>> {
    let n = whole(a, name)?;
    anyhow::ensure!(n.is_none_or(|n| n >= min), "{}", crate::t!("{name} 至少为 {min}", "{name} must be {min} or more"));
    Ok(n)
}

/// A whole number, also if it was sent as text. None if left out.
fn whole(a: &Value, name: &str) -> Result<Option<i64>> {
    let v = &a[name];
    let n = v.as_i64().or_else(|| v.as_f64().filter(|f| f.fract() == 0.0).map(|f| f as i64)).or_else(|| v.as_str()?.trim().parse().ok());
    anyhow::ensure!(n.is_some() || v.is_null(), "{}", crate::t!("{name} 应该是整数", "{name} must be a whole number"));
    Ok(n)
}

fn agent_arg(a: &Value) -> Result<Option<AgentKind>> {
    text(a, "agent")?.map(|raw| AgentKind::parse(&raw).with_context(|| crate::t!("不认识的工具 {raw}（可选 claude / codex / agy）", "Unknown tool {raw} (choose claude / codex / agy)"))).transpose()
}

/// An error in the terms of the tools: options of the command line are no use here.
fn for_ai(e: &anyhow::Error) -> String {
    match e.downcast_ref::<PathGone>() {
        Some(g) => crate::t!(
            "这个会话的项目文件夹已经不在 {} 了。请问用户它现在在哪里，再把完整路径作为 project_dir 传给 restore_session。",
            "The project folder of this session isn't at {} any more. Ask the user where it is now, and pass its full path to restore_session as project_dir.",
            g.project
        ),
        None => format!("{e:#}"),
    }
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
            engine.archive_selected(&sel, engine.effective_put_away_mode(), false, &no_progress).and_then(|rep| {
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
            engine.index.set_request(&r.id, "failed", &for_ai(&e))?;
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
    /// What a character takes, on the safe side for every model. Ids, paths and
    /// JSON take far more than prose, because of their digits and signs.
    fn each(c: char) -> usize {
        match c {
            'a'..='z' | ' ' | '\t' | '\n' | '\r' => 1,
            'A'..='Z' => 2,
            '0'..='9' => 4,
            '\0'..='\x7f' => 3,
            c if crate::recall::is_cjk(c) || matches!(c as u32, 0x3000..=0x303F | 0xFF00..=0xFFEF) => 5,
            _ => 4,
        }
    }

    fn cost(text: &str) -> usize {
        text.chars().map(Self::each).sum()
    }

    /// How many characters of a text there is room for, with a heading and a note.
    fn holds(&self, text: &str) -> usize {
        let mut room = (MAX_TOKENS * 4).saturating_sub(self.used + 1000);
        text.chars().take_while(|c| Self::each(*c) <= room && { room -= Self::each(*c); true }).count()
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

fn recall_sessions(engine: &mut Engine, a: &Value, mut fresh: bool) -> Result<String> {
    let q = text(a, "query")?.context(s("query 不能为空", "query must not be empty"))?;
    let agent = agent_arg(a)?;
    let project = text(a, "project")?;
    let since_ms = at_least(a, "since_days", 1)?.map(|d| now_ms() - days_ms(d));
    let limit = at_least(a, "limit", 1)?.unwrap_or(8).min(30) as usize;
    let neighbors = at_least(a, "neighbors", 0)?.unwrap_or(1).min(3) as usize;

    let rq = crate::recall::RecallQuery { query: q.clone(), agent, project, since_ms, limit, neighbors, ..Default::default() };
    let res = loop {
        if !crate::recall::paused(engine)? {
            crate::recall::catch_up(engine, crate::recall::CATCH_UP, || true)?;
        }
        let res = engine.recall(&rq)?;
        if fresh || !res.hits.is_empty() {
            break res;
        }
        engine.scan(&no_progress)?;
        fresh = true;
    };
    if res.hits.is_empty() {
        let q = crate::redact::one_line(&q, 200);
        return Ok(crate::t!(
            "没有找到与「{q}」相关的内容（模式：{}，已索引 {}/{} 个会话）。",
            "No passages matched \"{q}\" (mode: {}, {}/{} sessions indexed).",
            res.mode.as_str(),
            res.coverage.fts_indexed_sessions,
            res.coverage.discovered_sessions
        ));
    }

    let intro = |n: usize| {
        crate::t!(
            "找到 {} 处相关内容（模式：{} · {} ms）：\n",
            "Found {} matching passages, verbatim (mode: {} · {} ms):\n",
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
            "\n为控制长度，省略了 {hits} 处相关内容和 {near} 段相邻片段。可以用 project、agent 或 since_days 缩小范围，或用 read_session 阅读。\n",
            "\nLeft out to keep this short: {hits} more matching and {near} neighboring passages. Narrow it down with project, agent or since_days, or read on with read_session.\n"
        )
    };
    let tip = s(
        "\n提示：要读某个片段前后的完整对话，用它的 session_id 调用 read_session，offset 取 messages 起始编号减 1（或更小）。长消息只显示开头，加上 from=0 可以一次读到更多。",
        "\nTip: To read more around a passage, call read_session with its session_id and an offset of the first message number minus 1 (or less). A long message only shows its beginning; add from=0 to get more of it at once.",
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
            if h.title.is_empty() { s("(无标题)", "(untitled)").to_string() } else { crate::redact::one_line(&h.title, 60) },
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

fn search(engine: &mut Engine, a: &Value, fresh: bool) -> Result<String> {
    let q = text(a, "query")?.unwrap_or_default();
    let limit = at_least(a, "limit", 1)?.unwrap_or(10).min(50) as usize;
    let f = Filter {
        agent: agent_arg(a)?,
        query: Some(q.clone()).filter(|q| !q.is_empty()),
        since_ms: at_least(a, "since_days", 1)?.map(|d| now_ms() - days_ms(d)),
        ..Default::default()
    };
    let project = text(a, "project")?.map(|s| s.to_lowercase());
    let list = |e: &Engine| -> Result<Vec<SessionRow>> {
        let mut rows = e.index.list_sessions(&f)?.0;
        rows.retain(|r| project.as_ref().is_none_or(|p| r.meta.project.to_lowercase().contains(p)));
        Ok(rows)
    };
    let mut rows = list(engine)?;
    if rows.is_empty() && !fresh {
        engine.scan(&no_progress)?;
        rows = list(engine)?;
    }
    let mut out = String::new();
    let clean = |t: &str| crate::redact::for_output(t, true);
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

fn read(engine: &mut Engine, a: &Value, fresh: bool) -> Result<String> {
    let include_tools = yes(a, "include_tools")?;
    let offset = at_least(a, "offset", 0)?.unwrap_or(0) as usize;
    let from = at_least(a, "from", 0)?.map(|n| n as usize);
    let limit = at_least(a, "limit", 1)?.unwrap_or(60).min(400) as usize;
    let last = at_least(a, "last", 1)?.map(|n| n.min(400) as usize);
    anyhow::ensure!(from.is_none() || last.is_none(), "{}", s("from 要和 offset 一起用，不能和 last 一起用", "from goes with offset, not with last"));
    let row = session(engine, a, fresh)?;
    let (row, parsed) = engine.conversation(&row.key, None)?;
    let messages = &parsed.turns;
    let total = messages.len();
    if offset > 0 && offset >= total && last.is_none() {
        return Ok(crate::t!("没有更多消息了：这个会话共 {total} 条（含工具调用）。", "No more messages: this session has {total} (counting tool calls)."));
    }
    let hide = engine.cfg.ai.mask_secrets;
    let opts = |first| RenderOpts { tools: true, clip: 0, hide, first };
    let title = to_markdown(&crate::redact::one_line(&crate::redact::for_output(&row.meta.title, hide), 200), &[], opts(0));
    let title = crate::transcript::with_note(title, parsed.missing(include_tools));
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
    let shown: Vec<usize> = (0..total).filter(|&i| include_tools || messages[i].role != Role::Tool || from.is_some() && i == offset).collect();
    // A message if there is room for it, or the part of it from character
    // `start` on, and where that ends if more follows.
    let mut fits = |i: usize, start: Option<usize>| -> Option<(String, Option<usize>)> {
        let (head, body) = message(&messages[i], opts(i));
        let at = start.unwrap_or(0);
        let rest = after(&body, at);
        let part = beginning(rest, if start.is_some() { pack.holds(rest) } else { CLIP });
        let mut md = format!("{head}\n\n{}{part}", if at > 0 { "…" } else { "" });
        let more = part.len() < rest.len();
        let end = at + part.chars().count();
        if more {
            md.push_str(&crate::t!(
                "…\n\n[这条消息还有 {} 个字符。接着读：offset={i}, from={end}]",
                "…\n\n[{} more characters in this message. To read on: offset={i}, from={end}]",
                rest[part.len()..].chars().count()
            ));
        }
        md.push_str("\n\n");
        pack.add(&md).then_some((md, more.then_some(end)))
    };
    if let Some(last) = last {
        // From the end backwards, as the end is what was asked for.
        let asked = &shown[shown.len().saturating_sub(last)..];
        let mut texts: Vec<String> = asked.iter().rev().map_while(|&i| Some(fits(i, None)?.0)).collect();
        texts.reverse();
        let from = asked.get(asked.len() - texts.len()).map_or(total, |i| i + 1);
        let more = if texts.len() < asked.len() { earlier(asked[0]) } else { String::new() };
        return Ok(header(from, total, &more) + &title + &texts.concat());
    }
    if let Some(at) = from.filter(|&at| at > 0) {
        let long = messages.get(offset).map_or(0, |m| message(m, opts(offset)).1.chars().count());
        if at >= long {
            return Ok(crate::t!("消息 #{} 没有更多内容了：它共 {long} 个字符。", "Nothing more in message #{}: it has {long} characters.", offset + 1));
        }
    }
    let here = &shown[shown.partition_point(|&i| i < offset)..];
    // Up to and including the last one shown, or all there is if none follows.
    let (mut out, mut end, mut more) = (String::new(), total, String::new());
    for (n, &i) in here.iter().enumerate() {
        let start = from.filter(|_| i == offset);
        match if n < limit { fits(i, start) } else { None } {
            // As much of a long message as there is room for: it comes first.
            Some((md, Some(at))) if start.is_some() => {
                out.push_str(&md);
                (end, more) = (i + 1, format!("next: offset={i}, from={at}\n"));
                break;
            }
            Some((md, _)) => out.push_str(&md),
            None => {
                end = here[n - 1] + 1;
                more = format!("next: offset={end}\n");
                break;
            }
        }
    }
    Ok(header((offset + 1).min(total), end, &more) + &title + &out)
}

/// One message as Markdown: its heading, and its text.
pub(crate) fn message(turn: &Turn, opts: RenderOpts) -> (String, String) {
    let md = to_markdown("", std::slice::from_ref(turn), opts);
    // First comes the line for the title.
    let mut parts = md.splitn(3, "\n\n").skip(1).map(|p| p.trim_end().to_string());
    (parts.next().unwrap_or_default(), parts.next().unwrap_or_default())
}

/// A text without its first `n` characters.
fn after(text: &str, n: usize) -> &str {
    &text[text.char_indices().nth(n).map_or(text.len(), |(i, _)| i)..]
}

/// The first `n` characters of a text. None of a secret at the end, unless
/// that would leave nothing: then reading on would never get past it.
pub(crate) fn beginning(text: &str, n: usize) -> &str {
    let whole = &text[..text.len() - after(text, n).len()];
    Some(crate::redact::cut_at(text, whole.len())).filter(|t| !t.is_empty()).unwrap_or(whole)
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
            *by_month.entry(d.with_timezone(&chrono::Local).format("%Y-%m").to_string()).or_default() += 1;
        }
        if !r.meta.model.is_empty() {
            *by_model.entry(crate::usage::model_name(r.agent, &r.meta.model)).or_default() += 1;
        }
        let p = by_project.entry(crate::redact::mask(&r.meta.project_name())).or_default();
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

fn asks_first(tool: &Value) -> bool {
    ASKS_FIRST.iter().any(|n| tool["name"] == *n)
}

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
    let tools: Vec<Value> = tools.as_array().into_iter().flatten().map(|t| json!({"name": t["name"], "asks_first": asks_first(t)})).collect();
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
    fn counts_what_a_tokenizer_would_or_more() {
        // In quarters of a token. The real numbers are those of o200k_base.
        for (text, real) in [
            ("检查点，", 3),
            ("The quick brown fox jumps over the lazy dog", 9),
            ("aaaaaaaa-1111-4222-8333-000000000001", 15),
            (r#"{"id":1,"path":"/w/a.rs"}"#, 12),
        ] {
            assert!(Pack::cost(text) >= real * 4, "{text}: {}", Pack::cost(text));
        }
        let mut p = Pack::default();
        assert!(p.add(&"中".repeat(6399)));
        assert!(!p.add("two words"), "no part of it");
        assert!(p.add("fives"));
        assert!(!p.add("x"));
        // Too long by itself: still in, or asking again would give the same.
        let mut p = Pack::default();
        p.reserve("title");
        assert!(p.add(&"中".repeat(6401)));
        assert!(!p.add("x"));
        // What it says it holds goes in, with a heading and a note.
        let mut p = Pack::default();
        p.reserve(&"x".repeat(1000));
        let n = p.holds(&"中".repeat(9000));
        assert_eq!(n, 6000);
        assert!(p.add("**AI** · #7") && p.add(&"中".repeat(n)) && p.add("[2 more characters in this message. To read on: offset=6, from=6000]"));
    }

    #[test]
    fn a_long_text_is_taken_in_parts() {
        let text = "日志 one 二 three";
        assert_eq!((after(text, 3), after(text, 99), beginning(text, 5), beginning(text, 99)), ("one 二 three", "", "日志 on", text));
        // A secret isn't cut in two, but one longer than a part doesn't stop the reading.
        let text = format!("key: sk-ant-api03-{}", "aB3dE6gH9".repeat(9));
        assert_eq!(beginning(&text, 20), "key: ");
        assert_eq!(beginning(after(&text, 5), 20).len(), 20);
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
    fn recall_sessions_tool_exposed_and_respects_ai_enabled() {
        let list = tools();
        let arr = list.as_array().expect("tools array");
        // Every tool that files a request is told apart from those that read.
        for t in arr {
            let asks = t["description"].as_str().unwrap().contains("request to approve") || t["description"].as_str().unwrap().contains("request the user must approve");
            let zh = t["description"].as_str().unwrap().contains("需要用户在 hibernut 里确认");
            assert_eq!(super::asks_first(t), asks || zh, "{}", t["name"]);
            assert_eq!(t["annotations"]["readOnlyHint"], !(asks || zh), "{}", t["name"]);
        }
        let rm = arr.iter().find(|t| t["name"] == "recall_sessions").expect("recall_sessions tool registered");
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
        let err = call(&mut engine, "recall_sessions", &json!({"query": "candle"})).unwrap_err();
        assert!(err.to_string().contains("AI"), "expected AI disabled error, got: {err}");

        engine.cfg.ai.enabled = true;
        // `serve` does this before the first call.
        engine.scan(&crate::engine::no_progress).unwrap();
        let out = call(&mut engine, "recall_sessions", &json!({"query": "candle ONNX", "neighbors": 1})).unwrap();
        assert!(out.contains(sid), "expected provenance session_id in output:\n{out}");
        assert!(out.contains("candle"), "expected verbatim hit in output:\n{out}");
        assert!(out.contains("turns: 1..1") && out.contains("messages: 1..2"), "expected where it is:\n{out}");
        assert!(!out.contains(secret), "secret leaked in MCP recall_sessions output:\n{out}");
        assert!(engine.index.requests(false).unwrap().is_empty(), "recall_sessions must be read-only with no approval request");
    }
}
