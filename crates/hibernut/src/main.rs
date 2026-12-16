use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use hibernut::agents::{self, AgentKind};
use hibernut::config::{Destination, DestinationKind, Paths};
use hibernut::engine::{Engine, PathGone, RestoreOpts};
use hibernut::index::{Filter, State};
use hibernut::util::{ago, human_bytes, parse_duration_ms};
use std::io::Write;
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "hibernut", version, about = "Let old AI coding sessions hibernate. Wake them anytime.\n让旧的 AI 编程会话冬眠，随时唤醒。")]
struct Cli {
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// 第一次使用：设置备份并显示恢复密钥（换电脑用 --recover）
    Init {
        #[arg(long)]
        recover: bool,
    },
    /// 一眼看懂：多少会话、占多大、能释放多少
    Status {
        #[arg(long)]
        json: bool,
    },
    /// 立刻备份有变化的会话
    Backup {
        #[arg(long)]
        json: bool,
    },
    /// 列出会话
    #[command(alias = "ls")]
    Sessions {
        #[arg(long)]
        agent: Option<String>,
        /// 只看已归档的
        #[arg(long)]
        archived: bool,
        /// 只看可以归档的（默认 7 天没打开）
        #[arg(long)]
        can_archive: bool,
        #[arg(long)]
        device: Option<String>,
        #[arg(long)]
        account: Option<String>,
        #[arg(long, short)]
        query: Option<String>,
        #[arg(long, default_value_t = 30)]
        limit: usize,
        /// 按大小排序
        #[arg(long)]
        by_size: bool,
        #[arg(long)]
        json: bool,
    },
    /// 查看一个会话的对话内容
    Show {
        id: String,
        /// 显示工具调用
        #[arg(long)]
        tools: bool,
        #[arg(long)]
        version: Option<String>,
    },
    /// 搜索所有会话（包括已归档、其他电脑的）
    Search {
        query: Vec<String>,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// 归档：先备份、校验，再从本机移走原文件
    Archive {
        /// 要收起的会话 id（不填则按 --older-than）
        ids: Vec<String>,
        #[arg(long, default_value = "7d")]
        older_than: String,
        #[arg(long)]
        agent: Option<String>,
        /// 移走：只留在备份位置，本机不留压缩副本
        #[arg(long = "move")]
        move_away: bool,
        #[arg(long)]
        dry_run: bool,
        #[arg(long, short)]
        yes: bool,
    },
    /// 删除：彻底删除会话，原文件和所有备份版本都不留
    Delete {
        /// 要删除的会话 id
        #[arg(required = true)]
        ids: Vec<String>,
        #[arg(long, short)]
        yes: bool,
    },
    /// 放回：把会话恢复到工具原来的位置，可以接着聊
    Restore {
        id: String,
        /// 恢复某个历史版本
        #[arg(long)]
        version: Option<String>,
        /// 另存为新会话（不覆盖原来的）
        #[arg(long)]
        as_new: bool,
        /// 项目换了位置：旧路径=新路径
        #[arg(long)]
        map: Option<String>,
        #[arg(long)]
        force: bool,
        #[arg(long)]
        dry_run: bool,
    },
    /// 一个会话的历史版本
    Versions { id: String },
    /// 导出成 Markdown
    Export {
        id: String,
        #[arg(long, short)]
        out: Option<PathBuf>,
        #[arg(long)]
        tools: bool,
        #[arg(long)]
        no_mask: bool,
    },
    /// 备份目的地（文件夹 / WebDAV / S3 / Google Drive）
    Dest {
        #[command(subcommand)]
        cmd: DestCmd,
    },
    /// 和所有目的地同步
    Sync,
    /// 按保留策略清理旧版本，回收空间
    Prune {
        #[arg(long)]
        dry_run: bool,
    },
    /// 检查备份是否完整（--deep 逐块解密校验）
    Verify {
        #[arg(long)]
        deep: bool,
    },
    /// 从备份库重建本机索引
    Reindex,
    /// 恢复密钥
    Key {
        #[command(subcommand)]
        cmd: KeyCmd,
    },
    /// 查看或修改设置
    Settings {
        key: Option<String>,
        value: Option<String>,
    },
    /// 有哪些电脑
    Devices,
    /// 后台运行：定时备份、同步、自动归档，并提供网页界面
    Daemon,
    /// 开机自动运行
    Service {
        #[command(subcommand)]
        cmd: ServiceCmd,
    },
    /// 打开网页界面
    Web {
        #[arg(long)]
        no_open: bool,
    },
    /// MCP 服务（给 AI 用）；`hibernut mcp install claude codex` 注册
    Mcp {
        #[command(subcommand)]
        cmd: Option<McpCmd>,
    },
    /// 终端界面
    Tui,
    /// 同意 AI 发来的请求
    Approve { id: Option<String> },
    /// 拒绝 AI 发来的请求
    Deny { id: String },
}

#[derive(Subcommand)]
#[allow(clippy::large_enum_variant)]
enum DestCmd {
    /// 添加：folder <路径> | webdav <地址> | s3 <endpoint> <bucket> | gdrive
    Add {
        kind: String,
        args: Vec<String>,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        username: Option<String>,
        #[arg(long, env = "HIBERNUT_DEST_PASSWORD", hide_env_values = true)]
        password: Option<String>,
        #[arg(long)]
        region: Option<String>,
        #[arg(long)]
        access_key_id: Option<String>,
        #[arg(long, env = "HIBERNUT_S3_SECRET", hide_env_values = true)]
        secret_access_key: Option<String>,
        #[arg(long, default_value = "")]
        root: String,
        #[arg(long, env = "HIBERNUT_GDRIVE_CLIENT_ID")]
        client_id: Option<String>,
        #[arg(long, env = "HIBERNUT_GDRIVE_CLIENT_SECRET", hide_env_values = true)]
        client_secret: Option<String>,
    },
    List,
    Remove { name: String },
}

#[derive(Subcommand)]
enum KeyCmd {
    /// 显示恢复密钥（换电脑或重装时用它找回所有备份）
    Show,
    /// 把恢复密钥写到文件
    Export { file: PathBuf },
    /// 标记为已保存
    Saved,
}

#[derive(Subcommand)]
enum ServiceCmd {
    Install,
    Uninstall,
    Status,
}

#[derive(Subcommand)]
enum McpCmd {
    /// 注册到 claude / codex / agy
    Install {
        targets: Vec<String>,
        #[arg(long)]
        dry_run: bool,
    },
}

fn main() {
    let cli = Cli::parse();
    if let Err(e) = run(cli) {
        if let Some(g) = e.downcast_ref::<PathGone>() {
            eprintln!("✗ {g}");
        } else {
            eprintln!("✗ {e:#}");
        }
        std::process::exit(1);
    }
}

fn progress(stage: &str, done: usize, total: usize, _detail: &str) {
    if total < 20 {
        return;
    }
    let label = match stage {
        "scan" => "扫描",
        "backup" => "备份",
        "archive" => "归档",
        "upload" => "上传",
        "download" => "下载",
        "prune" => "清理",
        "verify" => "校验",
        "reindex" => "重建索引",
        _ => stage,
    };
    if done == total || done.is_multiple_of(25) {
        eprint!("\r{label} {done}/{total}   ");
        if done == total {
            eprintln!();
        }
        let _ = std::io::stderr().flush();
    }
}

fn confirm(q: &str) -> bool {
    eprint!("{q} [y/N] ");
    let _ = std::io::stderr().flush();
    let mut s = String::new();
    let _ = std::io::stdin().read_line(&mut s);
    matches!(s.trim().to_lowercase().as_str(), "y" | "yes" | "是")
}

fn run(cli: Cli) -> Result<()> {
    let Some(cmd) = cli.cmd else {
        return status(false);
    };
    match cmd {
        Cmd::Init { recover } => init(recover),
        Cmd::Status { json } => status(json),
        Cmd::Backup { json } => {
            let mut e = Engine::open()?;
            let rep = e.backup(None, "manual", &progress)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&rep)?);
                return Ok(());
            }
            println!(
                "✓ 备份完成：{} 个会话有变化，新数据 {}，压缩加密后 {}",
                rep.snapshots,
                human_bytes(rep.new_bytes),
                human_bytes(rep.stored_bytes)
            );
            for (k, err) in &rep.failed {
                println!("  ✗ {k}：{err}");
            }
            if !e.cfg.destinations.is_empty() {
                sync_print(&mut e)?;
            }
            Ok(())
        }
        Cmd::Sessions { agent, archived, can_archive, device, account, query, limit, by_size, json } => {
            let mut e = Engine::open()?;
            e.scan(&progress)?;
            let rows = if can_archive {
                let days = e.cfg.auto_archive_days.unwrap_or(7) as i64;
                e.archive_candidates(days * 86_400_000)?
            } else {
                let f = Filter {
                    agent: agent.as_deref().map(parse_agent).transpose()?,
                    states: if archived { vec![State::Archived] } else { vec![] },
                    device,
                    account,
                    query,
                    limit: Some(limit),
                    sort_size: by_size,
                    ..Default::default()
                };
                e.index.list_sessions(&f)?.0
            };
            if json {
                println!("{}", serde_json::to_string_pretty(&rows)?);
                return Ok(());
            }
            if rows.is_empty() {
                println!("没有会话。");
            }
            for r in rows.iter().take(limit) {
                println!(
                    "{:<9} {} {} {:>9}  {} {}",
                    agents::short_id(&r.session_id),
                    agent_mark(r.agent),
                    hibernut::util::fit(&r.meta.title, 40),
                    human_bytes(r.size),
                    hibernut::util::fit(&ago(r.mtime), 9),
                    state_tag(&e, r)
                );
            }
            Ok(())
        }
        Cmd::Show { id, tools, version } => {
            let e = Engine::open()?;
            let row = e.resolve(&id)?;
            let (row, turns) = e.transcript(&row.key, version.as_deref())?;
            println!("{} · {} · {}", row.meta.title, row.agent.name(), row.meta.project);
            println!("{}", "─".repeat(60));
            let md = hibernut::transcript::to_markdown(&row.meta.title, &turns, hibernut::transcript::RenderOpts { tools, clip: 2000 });
            println!("{md}");
            Ok(())
        }
        Cmd::Search { query, limit } => {
            let mut e = Engine::open()?;
            e.scan(&progress)?;
            let q = query.join(" ");
            let f = Filter { query: Some(q.clone()), limit: Some(limit), ..Default::default() };
            let (rows, total) = e.index.list_sessions(&f)?;
            println!("找到 {total} 个会话");
            for r in rows {
                println!("{} {}  {}  {}", agents::short_id(&r.session_id), agent_mark(r.agent), r.meta.title, ago(r.mtime));
                let snip = e.index.snippet(&r.key, &q)?;
                if !snip.is_empty() {
                    println!("    …{snip}…");
                }
            }
            Ok(())
        }
        Cmd::Archive { ids, older_than, agent, move_away, dry_run, yes } => {
            let mode = if move_away { hibernut::engine::ArchiveMode::Move } else { hibernut::engine::ArchiveMode::Keep };
            let (verb, done_verb) = if move_away { ("移走", "已移走") } else { ("收起", "已收起") };
            let mut e = Engine::open()?;
            e.scan(&progress)?;
            let keys: Vec<String> = if ids.is_empty() {
                let ms = parse_duration_ms(&older_than)?;
                let agent = agent.as_deref().map(parse_agent).transpose()?;
                e.archive_candidates(ms)?.into_iter().filter(|r| agent.map(|a| a == r.agent).unwrap_or(true)).map(|r| r.key).collect()
            } else {
                ids.iter().map(|i| e.resolve(i).map(|r| r.key)).collect::<Result<_>>()?
            };
            if keys.is_empty() {
                println!("没有可以{verb}的会话。");
                return Ok(());
            }
            let plan = e.archive(&keys, mode, true, &progress)?;
            println!("将{verb} {} 个会话，本机约省 {}。", plan.archived.len(), human_bytes(plan.freed));
            for k in &plan.skipped_in_use {
                println!("  跳过（正在使用）：{k}");
            }
            if dry_run {
                return Ok(());
            }
            if !yes && !confirm("先备份并校验，确认无误后才会删掉原文件。继续？") {
                return Ok(());
            }
            let rep = e.archive(&plan.archived, mode, false, &progress)?;
            println!("✓ {done_verb} {} 个会话，本机省出 {}", rep.archived.len(), human_bytes(rep.freed));
            for (k, why) in &rep.skipped_other {
                println!("  跳过 {k}：{why}");
            }
            if !e.cfg.destinations.is_empty() {
                sync_print(&mut e)?;
            }
            Ok(())
        }
        Cmd::Delete { ids, yes } => {
            let mut e = Engine::open()?;
            let rows: Vec<_> = ids.iter().map(|i| e.resolve(i)).collect::<Result<_>>()?;
            for r in &rows {
                println!("  {}  {}", r.session_id, r.meta.title);
            }
            if !yes && !confirm(&format!("彻底删除这 {} 个会话？原文件和所有备份版本都会删掉，无法找回。", rows.len())) {
                return Ok(());
            }
            let keys: Vec<String> = rows.into_iter().map(|r| r.key).collect();
            let rep = e.delete(&keys, &progress)?;
            println!("✓ 已删除 {} 个会话，本机省出 {}", rep.deleted.len(), human_bytes(rep.freed));
            for k in &rep.skipped_in_use {
                println!("  跳过（正在使用）：{k}");
            }
            for (k, why) in &rep.skipped_other {
                println!("  跳过 {k}：{why}");
            }
            Ok(())
        }
        Cmd::Restore { id, version, as_new, map, force, dry_run } => {
            let mut e = Engine::open()?;
            let row = e.resolve(&id)?;
            let map = map
                .map(|m| {
                    let (a, b) = m.split_once('=').context("--map 的格式是 旧路径=新路径")?;
                    Ok::<_, anyhow::Error>((a.to_string(), b.to_string()))
                })
                .transpose()?;
            let snapshot = match version {
                Some(v) => Some(resolve_version(&e, &row, &v)?),
                None => None,
            };
            let rep = e.restore(&row.key, &RestoreOpts { snapshot, map, as_new, force, dry_run })?;
            if dry_run {
                println!("将写回 {} 个文件（{}），{} 个已是最新。", rep.files, human_bytes(rep.bytes), rep.skipped_same);
            } else {
                println!("✓ 已放回「{}」：{} 个文件，{}", row.meta.title, rep.files, human_bytes(rep.bytes));
            }
            if let Some(cmd) = rep.resume {
                println!("  继续对话：{cmd}");
            }
            Ok(())
        }
        Cmd::Versions { id } => {
            let e = Engine::open()?;
            let row = e.resolve(&id)?;
            println!("「{}」的历史版本：", row.meta.title);
            for (i, s) in e.index.snapshots_of(&row.root, &row.session_id)?.iter().enumerate() {
                let when = chrono::DateTime::from_timestamp_millis(s.created)
                    .map(|t| t.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string())
                    .unwrap_or_default();
                let why = match s.reason.as_str() {
                    "archive" => "归档前",
                    "external-change" => "检测到外部改写",
                    "before-restore" => "覆盖前",
                    "manual" => "手动",
                    _ => "",
                };
                println!(
                    "  {:>2}. {}  {}  {:>4} 轮  {:>9}  {}{}",
                    i + 1,
                    &s.id[..12.min(s.id.len())],
                    when,
                    s.turns,
                    human_bytes(s.size),
                    why,
                    if s.pinned { " 📌" } else { "" }
                );
            }
            println!("恢复某个版本：hibernut restore {} --version <序号或 id> [--as-new]", agents::short_id(&row.session_id));
            Ok(())
        }
        Cmd::Export { id, out, tools, no_mask } => {
            let e = Engine::open()?;
            let row = e.resolve(&id)?;
            let (row, turns) = e.transcript(&row.key, None)?;
            let mut md = hibernut::transcript::to_markdown(&row.meta.title, &turns, hibernut::transcript::RenderOpts { tools, clip: 0 });
            md = hibernut::redact::strip_blobs(&md);
            if !no_mask {
                md = hibernut::redact::mask(&md);
            }
            match out {
                Some(p) => {
                    std::fs::write(&p, md)?;
                    println!("✓ 已导出到 {}", p.display());
                }
                None => print!("{md}"),
            }
            Ok(())
        }
        Cmd::Dest { cmd } => dest(cmd),
        Cmd::Sync => {
            let mut e = Engine::open()?;
            if e.cfg.destinations.is_empty() {
                println!("还没有添加备份目的地。用 `hibernut dest add folder <路径>` 添加。");
                return Ok(());
            }
            sync_print(&mut e)
        }
        Cmd::Prune { dry_run } => {
            let mut e = Engine::open()?;
            let rep = e.prune(dry_run, &progress)?;
            println!(
                "{}删除 {} 个旧版本，移除 {} 个备份包，重写 {} 个，回收 {}",
                if dry_run { "将" } else { "✓ 已" },
                rep.snapshots_removed,
                rep.packs_removed,
                rep.packs_rewritten,
                human_bytes(rep.bytes_freed)
            );
            if !dry_run && rep.snapshots_removed + rep.packs_removed > 0 && !e.cfg.destinations.is_empty() {
                sync_print(&mut e)?;
            }
            Ok(())
        }
        Cmd::Verify { deep } => {
            let e = Engine::open()?;
            let rep = e.verify(deep, &progress)?;
            if rep.problems.is_empty() {
                println!("✓ {} 个版本、{} 个数据块全部完好{}", rep.snapshots, rep.chunks_checked, if deep { "（已逐块解密校验）" } else { "" });
            } else {
                println!("✗ 发现 {} 个问题：", rep.problems.len());
                for p in rep.problems.iter().take(30) {
                    println!("  {p}");
                }
                std::process::exit(2);
            }
            Ok(())
        }
        Cmd::Reindex => {
            let mut e = Engine::open()?;
            let n = e.reindex(&progress)?;
            println!("✓ 已从备份库读回 {n} 个版本");
            Ok(())
        }
        Cmd::Key { cmd } => {
            let mut e = Engine::open()?;
            match cmd {
                KeyCmd::Show => {
                    println!("恢复密钥（换电脑或重装时用它找回所有备份，请存到密码管理器）：\n");
                    println!("  {}\n", hibernut::crypto::pretty_recovery_key(&e.store.keys().recovery_key()));
                    if !e.cfg.recovery_key_saved {
                        println!("保存好之后运行 `hibernut key saved`。");
                    }
                }
                KeyCmd::Export { file } => {
                    hibernut::util::write_atomic(&file, format!("{}\n", e.store.keys().recovery_key()).as_bytes())?;
                    hibernut::config::restrict_permissions(&file);
                    e.cfg.recovery_key_saved = true;
                    e.save_config()?;
                    println!("✓ 已写入 {}（请移到安全的地方）", file.display());
                }
                KeyCmd::Saved => {
                    e.cfg.recovery_key_saved = true;
                    e.save_config()?;
                    println!("✓ 好的");
                }
            }
            Ok(())
        }
        Cmd::Settings { key, value } => {
            let mut e = Engine::open()?;
            match (key, value) {
                (Some(k), Some(v)) => {
                    e.cfg.set_key(&k, &v)?;
                    e.save_config()?;
                    println!("✓ {k} = {v}");
                }
                _ => print_settings(&e),
            }
            Ok(())
        }
        Cmd::Devices => {
            let e = Engine::open()?;
            for (id, name, os, updated, n) in e.index.devices()? {
                let me = if id == e.cfg.device_id { "（这台）" } else { "" };
                println!("{name}{me}  {os}  {n} 个会话  {}", ago(updated));
            }
            Ok(())
        }
        Cmd::Daemon => hibernut::web::run_daemon(),
        Cmd::Service { cmd } => service(cmd),
        Cmd::Web { no_open } => hibernut::web::run_foreground(!no_open),
        Cmd::Mcp { cmd } => match cmd {
            None => hibernut::mcp::serve(),
            Some(McpCmd::Install { targets, dry_run }) => {
                let t = if targets.is_empty() { vec!["claude".into(), "codex".into()] } else { targets };
                for line in hibernut::mcp::install(&t, dry_run)? {
                    println!("{line}");
                }
                Ok(())
            }
        },
        #[cfg(feature = "tui")]
        Cmd::Tui => hibernut::tui::run(),
        #[cfg(not(feature = "tui"))]
        Cmd::Tui => bail!("这个版本没有编译终端界面"),
        Cmd::Approve { id } => {
            let mut e = Engine::open()?;
            let pending = e.index.requests(true)?;
            let Some(id) = id else {
                if pending.is_empty() {
                    println!("没有待确认的请求。");
                }
                for r in pending {
                    println!("{}  {}  {}", r.id, r.summary, ago(r.created));
                }
                return Ok(());
            };
            let r = e.index.request(&id)?.context("找不到这个请求")?;
            println!("执行：{}", r.summary);
            let out = hibernut::mcp::execute_request(&mut e, &r.id)?;
            println!("✓ {out}");
            Ok(())
        }
        Cmd::Deny { id } => {
            let e = Engine::open()?;
            let r = e.index.request(&id)?.context("找不到这个请求")?;
            e.index.set_request(&r.id, "denied", "")?;
            println!("已拒绝：{}", r.summary);
            Ok(())
        }
    }
}

fn parse_agent(s: &str) -> Result<AgentKind> {
    AgentKind::parse(s).with_context(|| format!("不认识的工具 {s}（可选 claude / codex / agy）"))
}

fn agent_mark(a: AgentKind) -> &'static str {
    match a {
        AgentKind::Claude => "C",
        AgentKind::Codex => ">",
        AgentKind::Agy => "A",
    }
}

fn state_tag(e: &Engine, r: &hibernut::index::SessionRow) -> String {
    match r.state {
        State::Local if r.backed_up > 0 => "已备份".into(),
        State::Local => "".into(),
        State::Remote => format!("在 {}", e.device_label(&r.device)),
        s => s.label().into(),
    }
}

fn resolve_version(e: &Engine, row: &hibernut::index::SessionRow, v: &str) -> Result<String> {
    let snaps = e.index.snapshots_of(&row.root, &row.session_id)?;
    if let Ok(n) = v.parse::<usize>() {
        if n >= 1 && n <= snaps.len() && v.len() < 4 {
            return Ok(snaps[n - 1].id.clone());
        }
    }
    snaps.iter().find(|s| s.id.starts_with(v)).map(|s| s.id.clone()).context("找不到这个版本，用 `hibernut versions` 查看")
}

fn init(recover: bool) -> Result<()> {
    let paths = Paths::resolve()?;
    if recover {
        eprint!("输入恢复密钥：");
        let _ = std::io::stderr().flush();
        let mut s = String::new();
        std::io::stdin().read_line(&mut s)?;
        Engine::recover(&paths, &s)?;
        let mut e = Engine::open_at(paths)?;
        e.cfg.recovery_key_saved = true;
        e.save_config()?;
        println!("✓ 密钥已恢复。接着添加原来的备份目的地（hibernut dest add …），再运行 hibernut sync 就能看到所有会话。");
        return Ok(());
    }
    let mut e = Engine::open_at(paths)?;
    println!("hibernut 已就绪（{}）。", e.cfg.device_name);
    let rep = e.scan(&progress)?;
    let o = e.overview()?;
    println!("找到 {} 个会话，共 {}。", rep.found, human_bytes(o.raw_bytes));
    for a in &o.agents {
        println!("  {} {}：{} 个，{}", agent_mark(a.agent), a.name, a.sessions, human_bytes(a.raw));
    }
    println!("\n恢复密钥（换电脑或重装时用它找回所有备份，请存到密码管理器）：\n");
    println!("  {}\n", hibernut::crypto::pretty_recovery_key(&e.store.keys().recovery_key()));
    println!("下一步：");
    println!("  hibernut backup            立刻备份一次");
    println!("  hibernut service install   开机后自动在后台备份");
    println!("  hibernut web               打开界面");
    e.save_config()?;
    Ok(())
}

fn status(json: bool) -> Result<()> {
    let mut e = Engine::open()?;
    e.scan(&progress)?;
    let o = e.overview()?;
    if json {
        println!("{}", serde_json::to_string_pretty(&o)?);
        return Ok(());
    }
    println!("hibernut · {}", e.cfg.device_name);
    println!();
    println!(
        "  {} 个会话   原始 {}   备份 {}{}   可释放 {}",
        o.sessions,
        human_bytes(o.raw_bytes),
        human_bytes(o.stored_bytes),
        if o.ratio > 0.0 { format!("（压缩 {:.1}x）", o.ratio) } else { String::new() },
        human_bytes(o.archivable_bytes)
    );
    println!();
    for a in &o.agents {
        println!(
            "  {} {:<12} {:>4} 个  {:>9}  {} 个超过 {} 天没打开{}",
            agent_mark(a.agent),
            a.name,
            a.sessions,
            human_bytes(a.raw),
            a.archivable,
            o.archive_days,
            if a.archived > 0 { format!("，{} 个已归档", a.archived) } else { String::new() }
        );
    }
    println!();
    println!("  上次备份：{}", if o.last_backup > 0 { ago(o.last_backup) } else { "还没有".into() });
    for d in &o.destinations {
        let st = if !d.error.is_empty() {
            format!("出错：{}", hibernut::util::clip(&d.error, 60))
        } else if d.last_sync > 0 {
            format!("{}同步", ago(d.last_sync))
        } else {
            "还没同步".into()
        };
        println!("  {}（{}）：{}", d.name, d.kind, st);
    }
    if !o.recovery_key_saved {
        println!("\n  ! 还没保存恢复密钥：运行 hibernut key show");
    }
    if o.pending_requests > 0 {
        println!("\n  ! 有 {} 个 AI 请求等你确认：hibernut approve", o.pending_requests);
    }
    if o.archivable > 0 {
        println!("\n  归档 {} 个旧会话可释放 {}：hibernut archive", o.archivable, human_bytes(o.archivable_bytes));
    }
    Ok(())
}

fn sync_print(e: &mut Engine) -> Result<()> {
    for r in e.sync(&progress)? {
        match r.error {
            Some(err) => println!("  ✗ {}：{err}", r.destination),
            None => println!(
                "  ✓ {}：上传 {} 个（{}），收到 {} 个版本",
                r.destination,
                r.uploaded,
                human_bytes(r.uploaded_bytes),
                r.imported_snapshots
            ),
        }
    }
    Ok(())
}

fn print_settings(e: &Engine) {
    let c = &e.cfg;
    let onoff = |b: bool| if b { "开" } else { "关" };
    println!("device-name      {}", c.device_name);
    println!("auto-backup      {}（每 {} 分钟）", onoff(c.auto_backup), c.backup_interval_min);
    println!("auto-archive     {}", c.auto_archive_days.map(|d| format!("{d} 天没打开就归档")).unwrap_or("手动".into()));
    println!("compression      {}", c.compression_level);
    println!("retention        每天 {} / 每周 {} / 每月 {}", c.retention.daily, c.retention.weekly, c.retention.monthly);
    println!("agent.claude     {}", onoff(c.agents.claude));
    println!("agent.codex      {}", onoff(c.agents.codex));
    println!("agent.agy        {}", onoff(c.agents.agy));
    println!("ai               {}", onoff(c.ai.enabled));
    println!("ai-mask          {}", onoff(c.ai.mask_secrets));
    println!("web-port         {}", c.web.port);
    println!("paused           {}", onoff(c.paused));
    println!("\n修改：hibernut settings <名称> <值>，例如 hibernut settings auto-archive 14d");
}

fn dest(cmd: DestCmd) -> Result<()> {
    let mut e = Engine::open()?;
    match cmd {
        DestCmd::List => {
            if e.cfg.destinations.is_empty() {
                println!("只备份在本机（{}）。", e.paths.store_dir().display());
            }
            for d in &e.cfg.destinations {
                let where_ = match &d.kind {
                    DestinationKind::Folder { path } => path.display().to_string(),
                    DestinationKind::Webdav { endpoint, .. } => endpoint.clone(),
                    DestinationKind::S3 { endpoint, bucket, .. } => format!("{endpoint}/{bucket}"),
                    DestinationKind::Gdrive { root, .. } => format!("Google Drive/{}", if root.is_empty() { "hibernut-store" } else { root }),
                };
                println!("{}  {}  {}", d.name, hibernut::backend::kind_label(&d.kind), where_);
            }
        }
        DestCmd::Remove { name } => {
            let before = e.cfg.destinations.len();
            e.cfg.destinations.retain(|d| d.name != name);
            anyhow::ensure!(e.cfg.destinations.len() < before, "没有叫 {name} 的目的地");
            e.save_config()?;
            println!("✓ 已移除 {name}（那里已有的备份文件不会被删除）");
        }
        DestCmd::Add { kind, args, name, username, password, region, access_key_id, secret_access_key, root, client_id, client_secret } => {
            let arg = |i: usize, what: &str| args.get(i).cloned().with_context(|| format!("缺少{what}"));
            let (default_name, k) = match kind.as_str() {
                "folder" | "dir" | "nas" => {
                    let p = PathBuf::from(arg(0, "文件夹路径")?);
                    let p = if p.is_absolute() { p } else { std::env::current_dir()?.join(p) };
                    std::fs::create_dir_all(&p).with_context(|| format!("无法使用 {}", p.display()))?;
                    let n = p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or("文件夹".into());
                    (n, DestinationKind::Folder { path: p })
                }
                "webdav" => (
                    "WebDAV".to_string(),
                    DestinationKind::Webdav {
                        endpoint: arg(0, " WebDAV 地址")?,
                        username: username.unwrap_or_default(),
                        password: password.unwrap_or_default(),
                        root: root.clone(),
                    },
                ),
                "s3" | "r2" | "oss" | "cos" => (
                    "对象存储".to_string(),
                    DestinationKind::S3 {
                        endpoint: arg(0, " endpoint")?,
                        bucket: arg(1, " bucket")?,
                        region: region.unwrap_or_default(),
                        access_key_id: access_key_id.context("缺少 --access-key-id")?,
                        secret_access_key: secret_access_key.context("缺少 --secret-access-key（或环境变量 HIBERNUT_S3_SECRET）")?,
                        root: root.clone(),
                    },
                ),
                "gdrive" | "google-drive" | "drive" => {
                    let cid = client_id.context("Google Drive 需要你自己的 OAuth 客户端：--client-id 和 --client-secret（见 README）")?;
                    let secret = client_secret.context("缺少 --client-secret")?;
                    let token = hibernut::web::google_oauth(&cid, &secret)?;
                    ("Google Drive".to_string(), DestinationKind::Gdrive { refresh_token: token, client_id: cid, client_secret: secret, root: root.clone() })
                }
                k => bail!("不支持的类型 {k}（可选 folder / webdav / s3 / gdrive）"),
            };
            let name = name.unwrap_or(default_name);
            anyhow::ensure!(!e.cfg.destinations.iter().any(|d| d.name == name), "已经有叫 {name} 的目的地，用 --name 换个名字");
            let d = Destination { name: name.clone(), kind: k };
            // Check it works before saving.
            let b = hibernut::backend::open_destination(&d)?;
            b.put("hibernut-check", b"ok").context("写入测试失败")?;
            anyhow::ensure!(b.get("hibernut-check")? == b"ok", "读回测试失败");
            b.delete("hibernut-check")?;
            e.cfg.destinations.push(d);
            e.save_config()?;
            println!("✓ 已添加 {name}。正在第一次同步…");
            let mut e = Engine::open()?;
            sync_print(&mut e)?;
        }
    }
    Ok(())
}

fn service(cmd: ServiceCmd) -> Result<()> {
    let exe = std::env::current_exe()?;
    let home = dirs::home_dir().context("找不到用户目录")?;
    #[cfg(target_os = "macos")]
    {
        let plist = home.join("Library/LaunchAgents/com.hibernut.daemon.plist");
        let log = home.join("Library/Logs/hibernut.log");
        match cmd {
            ServiceCmd::Install => {
                let mut env = String::new();
                if let Ok(h) = std::env::var("HIBERNUT_HOME") {
                    env = format!("<key>EnvironmentVariables</key><dict><key>HIBERNUT_HOME</key><string>{h}</string></dict>");
                }
                let body = format!(
                    r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>Label</key><string>com.hibernut.daemon</string>
<key>ProgramArguments</key><array><string>{}</string><string>daemon</string></array>
<key>RunAtLoad</key><true/>
<key>KeepAlive</key><dict><key>SuccessfulExit</key><false/></dict>
<key>ProcessType</key><string>Background</string>
<key>LowPriorityIO</key><true/>
<key>Nice</key><integer>10</integer>
<key>StandardOutPath</key><string>{}</string>
<key>StandardErrorPath</key><string>{}</string>
{env}
</dict></plist>
"#,
                    exe.display(),
                    log.display(),
                    log.display()
                );
                hibernut::util::write_atomic(&plist, body.as_bytes())?;
                let _ = std::process::Command::new("launchctl").args(["unload", &plist.to_string_lossy()]).output();
                let st = std::process::Command::new("launchctl").args(["load", "-w", &plist.to_string_lossy()]).status()?;
                anyhow::ensure!(st.success(), "launchctl load 失败");
                println!("✓ 已设置开机自动运行（{}）", plist.display());
            }
            ServiceCmd::Uninstall => {
                let _ = std::process::Command::new("launchctl").args(["unload", "-w", &plist.to_string_lossy()]).status();
                let _ = std::fs::remove_file(&plist);
                println!("✓ 已取消开机自动运行");
            }
            ServiceCmd::Status => {
                let out = std::process::Command::new("launchctl").args(["list", "com.hibernut.daemon"]).output()?;
                println!("{}", if out.status.success() { "正在后台运行" } else { "没有在后台运行" });
            }
        }
        Ok(())
    }
    #[cfg(target_os = "linux")]
    {
        let unit = home.join(".config/systemd/user/hibernut.service");
        match cmd {
            ServiceCmd::Install => {
                let mut env = String::new();
                if let Ok(h) = std::env::var("HIBERNUT_HOME") {
                    env = format!("Environment=HIBERNUT_HOME={h}\n");
                }
                let body = format!(
                    "[Unit]\nDescription=hibernut — back up AI coding sessions\n\n[Service]\nExecStart={} daemon\n{env}Restart=on-failure\nNice=10\nIOSchedulingClass=idle\n\n[Install]\nWantedBy=default.target\n",
                    exe.display()
                );
                hibernut::util::write_atomic(&unit, body.as_bytes())?;
                let _ = std::process::Command::new("systemctl").args(["--user", "daemon-reload"]).status();
                let st = std::process::Command::new("systemctl").args(["--user", "enable", "--now", "hibernut.service"]).status()?;
                anyhow::ensure!(st.success(), "systemctl --user enable 失败");
                println!("✓ 已设置开机自动运行（{}）", unit.display());
            }
            ServiceCmd::Uninstall => {
                let _ = std::process::Command::new("systemctl").args(["--user", "disable", "--now", "hibernut.service"]).status();
                let _ = std::fs::remove_file(&unit);
                println!("✓ 已取消开机自动运行");
            }
            ServiceCmd::Status => {
                let st = std::process::Command::new("systemctl").args(["--user", "is-active", "hibernut.service"]).status()?;
                println!("{}", if st.success() { "正在后台运行" } else { "没有在后台运行" });
            }
        }
        Ok(())
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = (cmd, exe, home);
        bail!("这个系统上请用任务计划程序运行 `hibernut daemon`")
    }
}
