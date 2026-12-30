//! The `hibernut` command line. Also run by the desktop app when it is started
//! under the name `hibernut` (one binary in the app bundle, not two).

use anyhow::{bail, Context, Result};
use clap::{Arg, ArgAction, Command, CommandFactory, FromArgMatches, Parser, Subcommand};
use crate::agents::{self, AgentKind};
use crate::config::{Destination, DestinationKind, Paths};
use crate::crypto::KeyError;
use crate::engine::{Engine, PathGone, RestoreOpts};
use crate::i18n::s;
use crate::index::{Filter, State};
use crate::prompt;
use crate::t;
use crate::util::{ago, human_bytes, parse_duration_ms};
use std::io::Write;
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "hibernut", version, about = "Archive inactive AI coding sessions, recall verbatim passages, and track token usage.")]
struct Cli {
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// First run: find your sessions and show what to do next
    Init,
    /// At a glance: how many sessions, how much space, how much you can free
    Status {
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
    /// Tokens used, by model, tool or day, with the cost at list price
    Usage {
        /// today, 7d, 30d (any number of days) or all
        #[arg(long, default_value = "30d")]
        range: String,
        /// Only this tool: claude, codex or agy
        #[arg(long)]
        agent: Option<String>,
        /// One line per model, tool, day (hours for today, months for a long time) or single request
        #[arg(long, default_value = "model", value_parser = ["model", "tool", "day", "request"])]
        by: String,
        /// Only this session (its id can be shortened)
        #[arg(long)]
        session: Option<String>,
        /// With --by request: how many to list, newest first
        #[arg(long, default_value_t = 20)]
        limit: usize,
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
    /// Back up changed sessions now
    Backup {
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
    /// List sessions
    #[command(alias = "ls")]
    Sessions {
        /// Only this tool: claude, codex or agy
        #[arg(long)]
        agent: Option<String>,
        /// Only archived sessions
        #[arg(long)]
        archived: bool,
        /// Only inactive sessions ready to archive (not opened for 30 days by default)
        #[arg(long)]
        can_archive: bool,
        /// Only sessions from this device (device id)
        #[arg(long)]
        device: Option<String>,
        /// Only sessions from this account
        #[arg(long)]
        account: Option<String>,
        /// Only sessions that match these words
        #[arg(long, short)]
        query: Option<String>,
        /// Show at most this many
        #[arg(long, default_value_t = 30)]
        limit: usize,
        /// Sort by size
        #[arg(long)]
        by_size: bool,
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
    /// Read a session's conversation
    Show {
        /// Session id (the first few characters are enough)
        id: String,
        /// Include tool calls
        #[arg(long)]
        tools: bool,
        /// Show an older version (number or id from `hibernut versions`)
        #[arg(long)]
        version: Option<String>,
    },
    /// Search all sessions (including archived ones and other computers')
    Search {
        /// Words to look for
        query: Vec<String>,
        /// Show at most this many
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// Recall past decisions, bug fixes, and rationale verbatim across tools
    Recall {
        /// Question, decision topic, code identifier, or error text
        #[arg(required = true)]
        query: Vec<String>,
        /// Only this tool: claude, codex or agy
        #[arg(long)]
        agent: Option<String>,
        /// Only sessions whose project path contains this text
        #[arg(long)]
        project: Option<String>,
        /// Only within this recent duration, e.g. 30d, 7d, 12h
        #[arg(long)]
        since: Option<String>,
        /// Show at most this many passages
        #[arg(long, default_value_t = 8)]
        limit: usize,
        /// Attach this many neighboring chunks before and after each hit (0-3)
        #[arg(long, default_value_t = 1)]
        neighbors: usize,
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
    /// Semantic memory index and local embedding model
    Memory {
        /// Print JSON
        #[arg(long)]
        json: bool,
        #[command(subcommand)]
        cmd: Option<MemoryCmd>,
    },
    /// Archive inactive sessions: compress/back up and verify, then remove originals; restore anytime
    #[command(alias = "put-away")]
    Archive {
        /// Sessions to archive (leave out to pick by --older-than or configured old_after_days)
        ids: Vec<String>,
        /// Sessions not opened for this long, e.g. 30d or 14d (defaults to configured old-after days)
        #[arg(long)]
        older_than: Option<String>,
        /// Only this tool: claude, codex or agy
        #[arg(long)]
        agent: Option<String>,
        /// Offload to backup locations instead of keeping a compressed copy here
        #[arg(long = "move")]
        move_away: bool,
        /// With --move: offload every locally compressed archived session
        #[arg(long, requires = "move_away")]
        hibernated: bool,
        /// Show what would happen without doing it
        #[arg(long)]
        dry_run: bool,
        /// Don't ask before going ahead
        #[arg(long, short)]
        yes: bool,
    },
    /// Delete sessions for good: the originals and every backed-up version
    Delete {
        /// Sessions to delete
        #[arg(required = true)]
        ids: Vec<String>,
        /// Don't ask before going ahead
        #[arg(long, short)]
        yes: bool,
    },
    /// Restore an archived session and print the command to continue it
    Restore {
        /// Session to restore (the first few characters are enough)
        id: String,
        /// Restore an older version
        #[arg(long)]
        version: Option<String>,
        /// Save as a new session instead of replacing the current one
        #[arg(long)]
        as_new: bool,
        /// The project moved: OLD_PATH=NEW_PATH
        #[arg(long)]
        map: Option<String>,
        /// Overwrite a different version already here (it is backed up first)
        #[arg(long)]
        force: bool,
        /// Show what would happen without doing it
        #[arg(long)]
        dry_run: bool,
    },
    /// Restore a session in 1 step and print the command to continue it
    #[command(hide = true)]
    Wake {
        /// Session id or key (the first few characters are enough)
        session: String,
        /// Project folder on this computer, if the original folder moved
        #[arg(long)]
        project_dir: Option<String>,
        /// Overwrite a different version already on disk (backed up first)
        #[arg(long)]
        force: bool,
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
    /// A session's saved versions
    Versions {
        /// Session id
        id: String,
    },
    /// Export a session as Markdown
    Export {
        /// Session id
        id: String,
        /// Write to this file instead of the screen
        #[arg(long, short)]
        out: Option<PathBuf>,
        /// Include tool calls
        #[arg(long)]
        tools: bool,
        /// Don't hide secrets such as API keys and tokens
        #[arg(long)]
        no_mask: bool,
    },
    /// Backup locations (drive or NAS folder, WebDAV, S3/R2, Google Drive)
    Dest {
        #[command(subcommand)]
        cmd: DestCmd,
    },
    /// Sync with all backup locations
    Sync,
    /// Clean up old versions by the retention policy and free space
    Prune {
        /// Show what would happen without doing it
        #[arg(long)]
        dry_run: bool,
    },
    /// Check that the backups are complete
    Verify {
        /// Decrypt and check every chunk (slower)
        #[arg(long)]
        deep: bool,
    },
    /// Rebuild this computer's index from the backups
    Reindex,
    /// Recovery key
    Key {
        #[command(subcommand)]
        cmd: KeyCmd,
    },
    /// Show or change settings
    Settings {
        /// Setting name (leave out to list them all)
        key: Option<String>,
        /// New value
        value: Option<String>,
    },
    /// Computers that back up here
    Devices,
    /// Run in the background: scheduled backups, sync, auto-archive, and the web UI
    Daemon,
    /// Start automatically at login
    Service {
        #[command(subcommand)]
        cmd: ServiceCmd,
    },
    /// Open the web UI
    Web {
        /// Don't open the browser
        #[arg(long)]
        no_open: bool,
    },
    /// MCP server (for AI tools); register it with `hibernut mcp install claude codex`
    Mcp {
        #[command(subcommand)]
        cmd: Option<McpCmd>,
    },
    /// Terminal UI
    Tui,
    /// Update hibernut to the latest version
    Update {
        /// Only check, don't install
        #[arg(long)]
        check: bool,
        /// Don't ask before installing
        #[arg(long, short)]
        yes: bool,
    },
    /// Approve a request from an AI (no id: list pending requests)
    Approve {
        /// Request id
        id: Option<String>,
    },
    /// Turn down a request from an AI
    Deny {
        /// Request id
        id: String,
    },
}

#[derive(Subcommand)]
#[allow(clippy::large_enum_variant)]
enum DestCmd {
    /// Add one: folder <path> | webdav <url> | s3 <endpoint> <bucket> | gdrive
    Add {
        /// folder, webdav, s3 or gdrive
        kind: String,
        /// Path, URL, or endpoint and bucket
        args: Vec<String>,
        /// Name for this backup location
        #[arg(long)]
        name: Option<String>,
        /// WebDAV user name
        #[arg(long)]
        username: Option<String>,
        /// WebDAV password
        #[arg(long, env = "HIBERNUT_DEST_PASSWORD", hide_env_values = true)]
        password: Option<String>,
        /// S3 region
        #[arg(long)]
        region: Option<String>,
        /// S3 access key id
        #[arg(long)]
        access_key_id: Option<String>,
        /// S3 secret access key
        #[arg(long, env = "HIBERNUT_S3_SECRET", hide_env_values = true)]
        secret_access_key: Option<String>,
        /// Folder to use inside the backup location
        #[arg(long, default_value = "")]
        root: String,
        /// Read the backup passphrase from stdin (or set HIBERNUT_PASSPHRASE)
        #[arg(long)]
        passphrase_stdin: bool,
        /// Google OAuth client id
        #[arg(long, env = "HIBERNUT_GDRIVE_CLIENT_ID")]
        client_id: Option<String>,
        /// Google OAuth client secret
        #[arg(long, env = "HIBERNUT_GDRIVE_CLIENT_SECRET", hide_env_values = true)]
        client_secret: Option<String>,
    },
    /// List backup locations
    List,
    /// Remove a backup location (backups already there are kept)
    Remove {
        /// Name of the backup location
        name: String,
    },
}

#[derive(Subcommand)]
enum KeyCmd {
    /// Show the recovery key: it opens your backups without the passphrase
    Show,
    /// Write the recovery key to a file only you can read
    Export {
        /// File to write
        file: PathBuf,
        /// Replace the file if it exists
        #[arg(long)]
        force: bool,
    },
    /// Use an existing recovery key on this computer (typed in, or piped on stdin)
    Recover,
    /// Set or change the backup passphrase. A computer that already opened your backups keeps its access
    Passphrase {
        /// Read the backup passphrase from stdin (or set HIBERNUT_PASSPHRASE)
        #[arg(long)]
        passphrase_stdin: bool,
    },
    /// Mark the recovery key as saved
    #[command(hide = true)]
    Saved,
}

#[derive(Subcommand)]
enum ServiceCmd {
    /// Run in the background from login
    Install,
    /// Stop running at login
    Uninstall,
    /// Is it running in the background?
    Status,
}

#[derive(Subcommand)]
enum McpCmd {
    /// Register with claude / codex / agy
    Install {
        /// claude, codex, agy (default: claude codex)
        targets: Vec<String>,
        /// Show what would change without changing it
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Subcommand)]
enum MemoryCmd {
    /// Show memory index status and local embedding model state
    Status {
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
    /// Download the local bilingual embedding model and index sessions
    Enable {
        /// Index at most this many sessions right now (default: all; 0 to only download model)
        #[arg(long)]
        limit: Option<usize>,
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
    /// Download the local bilingual embedding model
    Download {
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
    /// Run bounded indexing on unindexed or changed sessions
    Backfill {
        /// Index at most this many sessions in this run
        #[arg(long)]
        limit: Option<usize>,
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
    /// Rebuild the semantic memory index from scratch
    Rebuild {
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
}

/// Chinese help text: (subcommand, about, [(arg id, help)]).
type HelpZh = &'static [(&'static str, &'static str, &'static [(&'static str, &'static str)])];

const DRY_RUN_ZH: (&str, &str) = ("dry_run", "只看会怎样，不真的执行");
const JSON_ZH: (&str, &str) = ("json", "输出 JSON");
const YES_ZH: (&str, &str) = ("yes", "不再询问，直接执行");
const AGENT_ZH: (&str, &str) = ("agent", "只看这个工具：claude、codex 或 agy");

const CMD_ZH: HelpZh = &[
    ("init", "第一次使用：找到会话，告诉你下一步", &[]),
    ("status", "一眼看懂：多少会话、占多大、能释放多少", &[JSON_ZH]),
    (
        "usage",
        "Token 用量统计：按模型、工具或日期汇总，并按牌价估算费用",
        &[
            ("range", "today、7d、30d（任意天数）或 all"),
            AGENT_ZH,
            ("by", "按 model（模型）、tool（工具）、day（日期；today 按小时，时间很长时按月）或 request（逐个请求）分行"),
            ("session", "只看这个会话（id 可以只输前几位）"),
            ("limit", "配合 --by request：列出最近多少个请求"),
            JSON_ZH,
        ],
    ),
    ("backup", "立刻备份有变化的会话", &[JSON_ZH]),
    (
        "sessions",
        "列出会话",
        &[
            AGENT_ZH,
            ("archived", "只看已归档会话"),
            ("can_archive", "只看待归档的旧会话（默认 30 天未打开）"),
            ("device", "只看这台设备的（设备 id）"),
            ("account", "只看这个账号的"),
            ("query", "只看包含这些词的"),
            ("limit", "最多显示多少个"),
            ("by_size", "按大小排序"),
            JSON_ZH,
        ],
    ),
    (
        "show",
        "查看一个会话的对话内容",
        &[("id", "会话 id（前几位就够）"), ("tools", "显示工具调用"), ("version", "看某个历史版本（`hibernut versions` 里的序号或 id）")],
    ),
    ("search", "搜索所有会话（包括已归档的、其他电脑的）", &[("query", "要找的词"), ("limit", "最多显示多少个")]),
    (
        "recall",
        "会话记忆：搜索历史对话中的技术决策、报错修复与配置记录（含已归档会话）",
        &[
            ("query", "要搜索的问题、决策主题、代码标识符或报错信息"),
            AGENT_ZH,
            ("project", "只看项目路径包含这段文字的会话"),
            ("since", "只看最近这段时间，例如 30d、7d、12h"),
            ("limit", "最多显示多少段匹配对话"),
            ("neighbors", "每条结果附带前后相邻片段数（0-3）"),
            JSON_ZH,
        ],
    ),
    ("memory", "语义记忆索引与本地双语向量模型", &[JSON_ZH]),
    (
        "archive",
        "归档旧会话：先压缩校验（或存入备份位置），再移除原文件；随时可恢复",
        &[
            ("ids", "要归档的会话 id（不填则按 --older-than）"),
            ("older_than", "多久未打开，例如 30d、14d"),
            AGENT_ZH,
            ("move_away", "归档至外部备份位置并释放本机全部空间"),
            DRY_RUN_ZH,
            YES_ZH,
        ],
    ),
    ("delete", "删除：彻底删除会话，原文件和所有备份版本都不留", &[("ids", "要删除的会话 id"), YES_ZH]),
    (
        "restore",
        "恢复：将已归档会话恢复到工具原位置，并输出继续对话命令",
        &[
            ("id", "要恢复的会话 id（前几位就够）"),
            ("version", "恢复某个历史版本"),
            ("as_new", "另存为新会话（不覆盖原来的）"),
            ("map", "项目换了位置：旧路径=新路径"),
            ("force", "覆盖本机已有的不同版本（会先备份）"),
            DRY_RUN_ZH,
        ],
    ),
    (
        "wake",
        "一键恢复：恢复已归档会话，并打印继续对话命令",
        &[
            ("session", "会话 id 或 key（前几位就够）"),
            ("project_dir", "项目在这台电脑上的目录（原目录不存在时指定）"),
            ("force", "覆盖本机已有的不同版本（会先备份）"),
            JSON_ZH,
        ],
    ),
    ("versions", "一个会话的历史版本", &[("id", "会话 id")]),
    (
        "export",
        "导出成 Markdown",
        &[("id", "会话 id"), ("out", "写到这个文件，而不是显示在屏幕上"), ("tools", "包含工具调用"), ("no_mask", "不隐藏 API 密钥、token 等敏感信息")],
    ),
    ("dest", "备份位置（移动硬盘或 NAS 文件夹 / WebDAV / S3、R2 / Google Drive）", &[]),
    ("sync", "和所有备份位置同步", &[]),
    ("prune", "按保留策略清理旧版本，回收空间", &[DRY_RUN_ZH]),
    ("verify", "检查备份是否完整", &[("deep", "逐块解密校验（较慢）")]),
    ("reindex", "从备份重建本机索引", &[]),
    ("key", "恢复密钥", &[]),
    ("settings", "查看或修改设置", &[("key", "设置名称（不填则列出全部）"), ("value", "新的值")]),
    ("devices", "有哪些电脑", &[]),
    ("daemon", "后台运行：定时备份、同步、自动归档，并提供网页界面", &[]),
    ("service", "开机自动运行", &[]),
    ("web", "打开网页界面", &[("no_open", "不自动打开浏览器")]),
    ("mcp", "MCP 服务（给 AI 用）；`hibernut mcp install claude codex` 注册", &[]),
    ("tui", "终端界面", &[]),
    ("approve", "同意 AI 发来的请求（不填 id 则列出待确认的）", &[("id", "请求 id")]),
    ("deny", "拒绝 AI 发来的请求", &[("id", "请求 id")]),
];

const DEST_ZH: HelpZh = &[
    (
        "add",
        "添加备份位置：folder <路径> | webdav <地址> | s3 <endpoint> <bucket> | gdrive",
        &[
            ("kind", "folder、webdav、s3 或 gdrive"),
            ("args", "路径、地址，或 endpoint 和 bucket"),
            ("name", "给这个备份位置起个名字"),
            ("username", "WebDAV 用户名"),
            ("password", "WebDAV 密码"),
            ("region", "S3 区域"),
            ("access_key_id", "S3 Access Key ID"),
            ("secret_access_key", "S3 Secret Access Key"),
            ("root", "在备份位置里使用的文件夹"),
            ("passphrase_stdin", "从标准输入读取备份密码（也可以用环境变量 HIBERNUT_PASSPHRASE）"),
            ("client_id", "Google OAuth 客户端 ID"),
            ("client_secret", "Google OAuth 客户端密钥"),
        ],
    ),
    ("list", "列出备份位置", &[]),
    ("remove", "移除备份位置（那里已有的备份不会删除）", &[("name", "备份位置的名字")]),
];

const KEY_ZH: HelpZh = &[
    ("show", "显示恢复密钥：不用备份密码也能打开你的备份", &[]),
    ("export", "把恢复密钥写到文件（只有你能读取）", &[("file", "要写入的文件"), ("force", "文件已存在时覆盖")]),
    ("recover", "在这台电脑上使用已有的恢复密钥（手动输入，或从标准输入传入）", &[]),
    (
        "passphrase",
        "设置或修改备份密码。已经打开过你备份的电脑仍然可以访问",
        &[("passphrase_stdin", "从标准输入读取备份密码（也可以用环境变量 HIBERNUT_PASSPHRASE）")],
    ),
    ("saved", "标记为已保存", &[]),
];

const SERVICE_ZH: HelpZh = &[("install", "开机后自动在后台运行", &[]), ("uninstall", "取消开机自动运行", &[]), ("status", "看看是否在后台运行", &[])];

const MCP_ZH: HelpZh = &[("install", "注册到 claude / codex / agy", &[("targets", "claude、codex、agy（默认 claude codex）"), ("dry_run", "只看会改什么，不真的修改")])];

const MEMORY_ZH: HelpZh = &[
    ("status", "查看记忆索引进度与本地向量模型状态", &[JSON_ZH]),
    ("enable", "下载本地双语向量模型并建立语义记忆索引", &[("limit", "本次最多索引多少个会话（默认全部；0 表示只下载模型）"), JSON_ZH]),
    ("download", "下载本地双语向量模型（缓存在本机，离线运行）", &[JSON_ZH]),
    ("backfill", "增量建立记忆索引（可限制单次会话数）", &[("limit", "本次最多索引多少个会话"), JSON_ZH]),
    ("rebuild", "从头重建本机语义记忆索引", &[JSON_ZH]),
];

fn apply_zh(cmd: Command, table: HelpZh) -> Command {
    table.iter().fold(cmd, |cmd, (name, about, args)| {
        // `mut_args` keeps the argument order (positionals depend on it).
        cmd.mut_subcommand(name, |c| {
            c.about(*about).mut_args(|a| match args.iter().find(|(id, _)| a.get_id() == *id) {
                Some((_, help)) => a.help(*help),
                None => a,
            })
        })
    })
}

/// Chinese headings for every (sub)command's help page.
fn zh_chrome(cmd: Command) -> Command {
    cmd.help_template("{before-help}{about-with-newline}\n用法: {usage}\n\n{all-args}{after-help}")
        .subcommand_help_heading("命令")
        .mut_args({
            // Under a custom heading clap sorts by display order, so keep positionals in place.
            let mut pos = 0;
            move |a| {
                if a.is_positional() {
                    pos += 1;
                    a.help_heading("参数").display_order(pos)
                } else {
                    a.help_heading("选项")
                }
            }
        })
        .mut_subcommands(zh_chrome)
}

/// The command line, with Chinese help when we speak Chinese.
fn cli_command() -> Command {
    let cmd = Cli::command();
    if !crate::i18n::zh() {
        return cmd;
    }
    let cmd = cmd
        .about("自动归档旧的 AI 编程会话，跨工具搜索历史对话与统计 Token 用量，随时一键恢复。")
        .disable_help_flag(true)
        .disable_version_flag(true)
        .arg(Arg::new("help").short('h').long("help").action(ArgAction::Help).global(true).help("显示帮助"))
        .arg(Arg::new("version").short('V').long("version").action(ArgAction::Version).help("显示版本"));
    let cmd = apply_zh(cmd, CMD_ZH)
        .mut_subcommand("dest", |c| apply_zh(c, DEST_ZH))
        .mut_subcommand("key", |c| apply_zh(c, KEY_ZH))
        .mut_subcommand("service", |c| apply_zh(c, SERVICE_ZH))
        .mut_subcommand("mcp", |c| apply_zh(c, MCP_ZH))
        .mut_subcommand("memory", |c| apply_zh(c, MEMORY_ZH));
    let mut cmd = zh_chrome(cmd);
    // The `help` subcommands only exist once the command is built.
    cmd.build();
    zh_help_subcommand(&mut cmd);
    cmd
}

fn zh_help_subcommand(cmd: &mut Command) {
    for c in cmd.get_subcommands_mut() {
        if c.get_name() == "help" {
            *c = std::mem::take(c).about("显示帮助（或某个命令的帮助）");
        } else {
            zh_help_subcommand(c);
        }
    }
}

/// The `language` setting, read without touching anything else.
fn language_pref() -> String {
    Paths::resolve()
        .ok()
        .and_then(|p| std::fs::read_to_string(p.config_file).ok())
        .and_then(|text| toml::from_str::<toml::Table>(&text).ok())
        .and_then(|t| t.get("language")?.as_str().map(str::to_string))
        .unwrap_or_else(|| "auto".into())
}

pub fn main() {
    crate::update::clean_old_exe();
    crate::i18n::set(&language_pref());
    let mut cmd = cli_command();
    let matches = cmd.get_matches_mut();
    let cli = Cli::from_arg_matches(&matches).map_err(|e| e.format(&mut cmd)).unwrap_or_else(|e| e.exit());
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
        "scan" => s("扫描", "Scanning"),
        "usage" => s("统计 token", "Counting tokens"),
        "backup" => s("备份", "Backing up"),
        "archive" => s("归档", "Archiving"),
        "delete" => s("删除", "Deleting"),
        "sync" => s("同步", "Syncing"),
        "upload" => s("上传", "Uploading"),
        "download" => s("下载", "Downloading"),
        "prune" => s("清理", "Cleaning up"),
        "verify" => s("校验", "Verifying"),
        "reindex" => s("重建索引", "Rebuilding index"),
        "embed" => s("建立语义索引", "Embedding sessions"),
        "index" | "memory" | "backfill" => s("建立记忆索引", "Indexing memory"),
        "model" => s("下载语义模型", "Downloading model"),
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

fn update(check_only: bool, yes: bool) -> Result<()> {
    let paths = Paths::resolve()?;
    crate::update::clean_leftovers(&paths);
    let st = crate::update::check(&paths);
    if !st.error.is_empty() {
        bail!("{}", st.error);
    }
    let (cur, new) = (st.current.clone(), st.latest.clone());
    if !st.available {
        println!("{}", t!("已经是最新版本（{cur}）", "Up to date ({cur})"));
        return Ok(());
    }
    println!("{}", t!("有新版本：{cur} → {new}", "New version: {cur} → {new}"));
    if !st.url.is_empty() {
        println!("  {}", st.url);
    }
    if check_only {
        return Ok(());
    }
    if !yes && !confirm(s("下载并安装？", "Download and install?"))? {
        return Ok(());
    }
    let last = std::sync::atomic::AtomicU64::new(0);
    let done = crate::update::install(&paths, &|d, t| {
        let step = d >> 20;
        if step != last.swap(step, std::sync::atomic::Ordering::Relaxed) || d == t {
            eprint!("\r{} {} / {}   ", s("下载", "Downloading"), human_bytes(d), human_bytes(t));
            let _ = std::io::stderr().flush();
        }
    })?;
    eprintln!();
    let v = done.version;
    match (done.kind.as_str(), done.restarting) {
        ("installer", _) => println!("{}", t!("✓ 已下载 {v}，正在后台安装，几秒后完成", "✓ Downloaded {v}. Installing in the background; it takes a few seconds.")),
        ("app", true) => println!("{}", t!("✓ 已更新到 {v}，hibernut 正在重新打开", "✓ Updated to {v}. hibernut is reopening.")),
        _ => println!("{}", t!("✓ 已更新到 {v}", "✓ Updated to {v}")),
    }
    Ok(())
}

fn confirm(q: &str) -> Result<bool> {
    use std::io::IsTerminal;
    if !std::io::stdin().is_terminal() {
        bail!(
            "{}",
            s(
                "检测到非交互终端，请加上 --yes（-y）确认执行，或用 --dry-run 预览。",
                "Non-interactive stdin detected; pass --yes (-y) to confirm, or --dry-run to preview."
            )
        );
    }
    eprint!("{q} [y/N] ");
    let _ = std::io::stderr().flush();
    let mut buf = String::new();
    std::io::stdin().read_line(&mut buf)?;
    Ok(matches!(buf.trim().to_lowercase().as_str(), "y" | "yes" | "是"))
}

fn en_sessions(n: usize) -> &'static str {
    if n == 1 { "session" } else { "sessions" }
}

fn en_sessions_u64(n: u64) -> &'static str {
    if n == 1 { "session" } else { "sessions" }
}

fn run(cli: Cli) -> Result<()> {
    let Some(cmd) = cli.cmd else {
        return status(false);
    };
    match cmd {
        Cmd::Init => init(),
        Cmd::Status { json } => status(json),
        Cmd::Usage { range, agent, by, session, limit, json } => usage(&range, agent.as_deref(), &by, session.as_deref(), limit, json),
        Cmd::Backup { json } => {
            let mut e = Engine::open()?;
            e.require_destination()?;
            let rep = e.backup(None, "manual", &progress)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&rep)?);
                return Ok(());
            }
            let snap_noun = en_sessions(rep.snapshots);
            println!(
                "{}",
                t!(
                    "✓ 备份完成：{} 个会话有变化，新增 {}，压缩加密后 {}",
                    "✓ Backed up {} changed {snap_noun}: {} new, {} compressed & encrypted",
                    rep.snapshots,
                    human_bytes(rep.new_bytes),
                    human_bytes(rep.stored_bytes)
                )
            );
            for (k, err) in &rep.failed {
                println!("{}", t!("  ✗ {k}：{err}", "  ✗ {k}: {err}"));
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
                let days = e.cfg.auto_archive_days.unwrap_or(e.cfg.old_after_days.max(1)) as i64;
                e.archive_candidates(days * 86_400_000)?
            } else {
                let f = Filter {
                    agent: agent.as_deref().map(parse_agent).transpose()?,
                    states: if archived { vec![State::Archived, State::Moved, State::Gone, State::Remote] } else { vec![] },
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
                println!("{}", s("没有会话。", "No sessions."));
            }
            for r in rows.iter().take(limit) {
                println!(
                    "{:<9} {} {} {:>9}  {} {}",
                    agents::short_id(&r.session_id),
                    agent_mark(r.agent),
                    crate::util::fit(&r.meta.title, 40),
                    human_bytes(r.size),
                    crate::util::fit(&ago(r.mtime), 9),
                    state_tag(&e, r)
                );
            }
            Ok(())
        }
        Cmd::Show { id, tools, version } => {
            let e = Engine::open()?;
            let row = e.resolve(&id)?;
            let version = version.map(|v| resolve_version(&e, &row, &v)).transpose()?;
            let (row, turns) = e.transcript(&row.key, version.as_deref())?;
            println!("{} · {} · {}", row.meta.title, row.agent.name(), row.meta.project);
            println!("{}", "─".repeat(60));
            let md = crate::transcript::to_markdown(&row.meta.title, &turns, crate::transcript::RenderOpts { tools, clip: 2000 });
            println!("{md}");
            Ok(())
        }
        Cmd::Search { query, limit } => {
            let mut e = Engine::open()?;
            e.scan(&progress)?;
            let q = query.join(" ");
            let f = Filter { query: Some(q.clone()), limit: Some(limit), ..Default::default() };
            let (rows, total) = e.index.list_sessions(&f)?;
            let total_noun = en_sessions(total);
            println!("{}", t!("找到 {total} 个会话", "Found {total} {total_noun}"));
            for r in rows {
                println!("{} {}  {}  {}", agents::short_id(&r.session_id), agent_mark(r.agent), r.meta.title, ago(r.mtime));
                let snip = e.index.snippet(&r.key, &q)?;
                if !snip.is_empty() {
                    println!("    …{snip}…");
                }
            }
            Ok(())
        }
        Cmd::Recall { query, agent, project, since, limit, neighbors, json } => {
            recall_cmd(&query, agent.as_deref(), project.as_deref(), since.as_deref(), limit, neighbors, json)
        }
        Cmd::Memory { json, cmd } => memory_cmd(cmd, json),
        Cmd::Archive { ids, older_than, agent, move_away, hibernated, dry_run, yes } => {
            let mut e = Engine::open()?;
            let mode = if move_away { crate::engine::ArchiveMode::Move } else { e.effective_put_away_mode() };
            let offloaded = mode == crate::engine::ArchiveMode::Move;
            e.scan(&progress)?;
            let keys: Vec<String> = if hibernated {
                e.hibernated_keys()?
            } else if ids.is_empty() {
                let ms = match &older_than {
                    Some(d) => parse_duration_ms(d)?,
                    None => e.cfg.old_after_days.max(1) as i64 * 86_400_000,
                };
                let agent = agent.as_deref().map(parse_agent).transpose()?;
                e.archive_candidates(ms)?.into_iter().filter(|r| agent.map(|a| a == r.agent).unwrap_or(true)).map(|r| r.key).collect()
            } else {
                ids.iter().map(|i| e.resolve(i).map(|r| r.key)).collect::<Result<_>>()?
            };
            if keys.is_empty() {
                println!("{}", s("没有待归档的会话。", "No inactive sessions ready to archive."));
                return Ok(());
            }
            let plan = e.archive(&keys, mode, true, &progress)?;
            let n = plan.archived.len();
            let noun = en_sessions(n);
            if plan.freed > 0 {
                let freed = human_bytes(plan.freed);
                println!("{}", t!("将归档 {n} 个会话，预计释放 {freed}。", "Will archive {n} {noun}, freeing ~{freed}."));
            } else {
                println!("{}", t!("将归档 {n} 个会话。", "Will archive {n} {noun}."));
            }
            for k in &plan.skipped_in_use {
                println!("{}", t!("  跳过（正在使用）：{k}", "  Skipped (in use): {k}"));
            }
            if dry_run {
                return Ok(());
            }
            if !yes
                && !confirm(s(
                    "会先压缩/备份并校验，确认完整后才移除原文件。继续？",
                    "Sessions will be verified before originals are removed. Continue?",
                ))?
            {
                return Ok(());
            }
            if e.check_recovery_key(&plan.archived).is_err() && !confirm_recovery_key(&mut e, yes)? {
                return Ok(());
            }
            let rep = e.archive(&plan.archived, mode, false, &progress)?;
            let n = rep.archived.len();
            let noun = en_sessions(n);
            if rep.freed > 0 {
                let freed = human_bytes(rep.freed);
                println!("{}", t!("✓ 已归档 {n} 个会话，释放 {freed}", "✓ Archived {n} {noun}, freeing {freed}"));
            } else {
                println!(
                    "{}",
                    t!(
                        "✓ 已归档 {n} 个会话（已校验并归档）",
                        "✓ Archived {n} {noun} (verified & stored in archive)"
                    )
                );
            }
            if !offloaded {
                let at = crate::util::tilde(&e.paths.store_dir());
                println!("{}", t!("  压缩存在 {at}，随时用 hibernut restore <id> 恢复", "  Compressed in {at}; restore anytime with hibernut restore <id>"));
            } else {
                println!("{}", s("  已安全存入备份位置，随时用 hibernut restore <id> 恢复", "  Stored in your backup location; restore anytime with hibernut restore <id>"));
            }
            for (k, why) in &rep.skipped_other {
                println!("{}", t!("  跳过 {k}：{why}", "  Skipped {k}: {why}"));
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
            let prompt = if rows.len() == 1 {
                s(
                    "彻底删除这 1 个会话？原文件和所有备份都会删掉，找不回来。",
                    "Delete this 1 session permanently? Originals and all backups will be removed. This can't be undone.",
                )
                .to_string()
            } else {
                t!(
                    "彻底删除这 {} 个会话？原文件和所有备份都会删掉，找不回来。",
                    "Delete these {} sessions permanently? Originals and all backups will be removed. This can't be undone.",
                    rows.len()
                )
            };
            if !yes && !confirm(&prompt)? {
                return Ok(());
            }
            let keys: Vec<String> = rows.into_iter().map(|r| r.key).collect();
            let rep = e.delete(&keys, &progress)?;
            let dn = rep.deleted.len();
            let dnoun = en_sessions(dn);
            if rep.freed > 0 {
                println!(
                    "{}",
                    t!("✓ 已删除 {dn} 个会话，本机释放 {}", "✓ Deleted {dn} {dnoun}, freeing {} locally", human_bytes(rep.freed))
                );
            } else {
                println!("{}", t!("✓ 已删除 {dn} 个会话", "✓ Deleted {dn} {dnoun}"));
            }
            for k in &rep.skipped_in_use {
                println!("{}", t!("  跳过（正在使用）：{k}", "  Skipped (in use): {k}"));
            }
            for (k, why) in &rep.skipped_other {
                println!("{}", t!("  跳过 {k}：{why}", "  Skipped {k}: {why}"));
            }
            Ok(())
        }
        Cmd::Restore { id, version, as_new, map, force, dry_run } => {
            let mut e = Engine::open()?;
            let row = match e.resolve(&id) {
                Ok(r) => r,
                Err(_) => {
                    e.scan(&progress)?;
                    e.resolve(&id)?
                }
            };
            if version.is_none() && !as_new && map.is_none() && !dry_run && row.state == State::Local && row.snapshot.is_empty() {
                let rep = e.wake(&row.key, None, force)?;
                println!(
                    "{}",
                    t!(
                        "✓ 「{}」处于活跃状态（{}）",
                        "✓ “{}” is already active ({})",
                        row.meta.title,
                        row.agent.name()
                    )
                );
                if let Some(cmd) = rep.resume {
                    println!("{}", t!("  继续对话：{cmd}", "  Resume with: {cmd}"));
                }
                return Ok(());
            }
            let map = map
                .map(|m| {
                    let (a, b) = m.split_once('=').context(s("--map 的格式是 旧路径=新路径", "--map takes OLD_PATH=NEW_PATH"))?;
                    Ok::<_, anyhow::Error>((a.to_string(), b.to_string()))
                })
                .transpose()?;
            let snapshot = match version {
                Some(v) => Some(resolve_version(&e, &row, &v)?),
                None => None,
            };
            let rep = e.restore(&row.key, &RestoreOpts { snapshot, map, as_new, force, dry_run })?;
            let fnoun = if rep.files == 1 { "file" } else { "files" };
            if dry_run {
                println!(
                    "{}",
                    t!(
                        "将写入 {} 个文件（{}），{} 个已是最新。",
                        "Would restore {} {fnoun} ({}), {} already up to date.",
                        rep.files,
                        human_bytes(rep.bytes),
                        rep.skipped_same
                    )
                );
            } else if rep.files == 0 && rep.skipped_same > 0 {
                println!(
                    "{}",
                    t!(
                        "✓ 「{}」处于活跃状态（{}）",
                        "✓ “{}” is already active ({})",
                        row.meta.title,
                        row.agent.name()
                    )
                );
            } else {
                println!(
                    "{}",
                    t!("✓ 已恢复「{}」：{} 个文件，{}", "✓ Restored “{}”: {} {fnoun}, {}", row.meta.title, rep.files, human_bytes(rep.bytes))
                );
            }
            if let Some(cmd) = rep.resume {
                println!("{}", t!("  继续对话：{cmd}", "  Resume with: {cmd}"));
            }
            Ok(())
        }
        Cmd::Wake { session, project_dir, force, json } => {
            let mut e = Engine::open()?;
            e.scan(&progress)?;
            let row = e.resolve(&session)?;
            let rep = e.wake(&row.key, project_dir.as_deref(), force)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&rep)?);
                return Ok(());
            }
            if rep.already_local {
                println!(
                    "{}",
                    t!(
                        "✓ 「{}」处于活跃状态（{}）",
                        "✓ “{}” is already active ({})",
                        row.meta.title,
                        row.agent.name()
                    )
                );
            } else {
                println!(
                    "{}",
                    t!(
                        "✓ 已恢复「{}」（{}）",
                        "✓ Restored “{}” ({})",
                        row.meta.title,
                        row.agent.name()
                    )
                );
            }
            if let Some(cmd) = &rep.resume {
                println!("{}", t!("  继续对话：{cmd}", "  Resume with: {cmd}"));
            }
            Ok(())
        }
        Cmd::Versions { id } => {
            let e = Engine::open()?;
            let row = e.resolve(&id)?;
            println!("{}", t!("「{}」的历史版本：", "Versions of “{}”:", row.meta.title));
            for (i, s) in e.index.versions_of(&row.root, &row.session_id, &e.cfg.device_id)?.iter().enumerate() {
                let when = chrono::DateTime::from_timestamp_millis(s.created)
                    .map(|t| t.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string())
                    .unwrap_or_default();
                let why = match s.reason.as_str() {
                    "archive" => crate::i18n::s("归档前", "before archiving"),
                    "external-change" => crate::i18n::s("检测到外部改写", "changed outside hibernut"),
                    "before-restore" => crate::i18n::s("覆盖前", "before being overwritten"),
                    "manual" => crate::i18n::s("手动", "manual"),
                    _ => "",
                };
                println!(
                    "{}",
                    t!(
                        "  {:>2}. {}  {}  {:>4} 轮  {:>9}  {}{}",
                        "  {:>2}. {}  {}  {:>4} turns  {:>9}  {}{}",
                        i + 1,
                        &s.id[..12.min(s.id.len())],
                        when,
                        s.turns,
                        human_bytes(s.size),
                        why,
                        if s.pinned { " 📌" } else { "" }
                    )
                );
            }
            println!(
                "{}",
                t!(
                    "恢复某个版本：hibernut restore {} --version <序号或 id> [--as-new]",
                    "Restore a version: hibernut restore {} --version <number or id> [--as-new]",
                    agents::short_id(&row.session_id)
                )
            );
            Ok(())
        }
        Cmd::Export { id, out, tools, no_mask } => {
            let e = Engine::open()?;
            let row = e.resolve(&id)?;
            let (row, turns) = e.transcript(&row.key, None)?;
            let mut md = crate::transcript::to_markdown(&row.meta.title, &turns, crate::transcript::RenderOpts { tools, clip: 0 });
            md = crate::redact::strip_blobs(&md);
            if !no_mask {
                md = crate::redact::mask(&md);
            }
            match out {
                Some(p) => {
                    crate::util::private_file().write(true).create(true).truncate(true).open(&p)?.write_all(md.as_bytes())?;
                    println!("{}", t!("✓ 已导出到 {}", "✓ Exported to {}", p.display()));
                }
                None => print!("{md}"),
            }
            Ok(())
        }
        Cmd::Dest { cmd } => dest(cmd),
        Cmd::Sync => {
            let mut e = Engine::open()?;
            if e.cfg.destinations.is_empty() {
                println!(
                    "{}",
                    s(
                        "还没有添加备份位置。用 `hibernut dest add folder <路径>` 添加。",
                        "No backup locations yet. Add one with `hibernut dest add folder <path>`."
                    )
                );
                return Ok(());
            }
            sync_print(&mut e)
        }
        Cmd::Prune { dry_run } => {
            let mut e = Engine::open()?;
            let rep = e.prune(dry_run, &progress)?;
            let (snaps, packs, rewritten, freed) = (rep.versions_removed, rep.packs_removed, rep.packs_rewritten, human_bytes(rep.bytes_freed));
            if dry_run {
                println!(
                    "{}",
                    t!(
                        "将删除 {snaps} 个旧版本，移除 {packs} 个备份包，重写 {rewritten} 个，回收 {freed}",
                        "Would delete {snaps} old versions, remove {packs} packs, and rewrite {rewritten}, freeing {freed}"
                    )
                );
            } else {
                println!(
                    "{}",
                    t!(
                        "✓ 已删除 {snaps} 个旧版本，移除 {packs} 个备份包，重写 {rewritten} 个，回收 {freed}",
                        "✓ Deleted {snaps} old versions, removed {packs} packs, and rewrote {rewritten}, freeing {freed}"
                    )
                );
            }
            if !dry_run && rep.snapshots_removed + rep.packs_removed > 0 && !e.cfg.destinations.is_empty() {
                sync_print(&mut e)?;
            }
            Ok(())
        }
        Cmd::Verify { deep } => {
            let e = Engine::open()?;
            let rep = e.verify(deep, &progress)?;
            if rep.problems.is_empty() {
                let how = if deep { s("（已逐块解密校验）", " (every chunk decrypted and checked)") } else { "" };
                println!(
                    "{}",
                    t!("✓ {} 个版本、{} 个数据块全部完好{how}", "✓ All {} versions and {} chunks are intact{how}", rep.snapshots, rep.chunks_checked)
                );
            } else {
                println!("{}", t!("✗ 发现 {} 个问题：", "✗ Found {} issues:", rep.problems.len()));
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
            println!("{}", t!("✓ 已从备份读取 {n} 个版本", "✓ Loaded {n} versions from backup"));
            Ok(())
        }
        Cmd::Key { cmd } => {
            if matches!(cmd, KeyCmd::Recover) {
                // Before anything is opened with the key it replaces.
                return key_recover();
            }
            let mut e = Engine::open()?;
            match cmd {
                KeyCmd::Recover => {}
                KeyCmd::Show => {
                    println!("{}\n", recovery_key_intro());
                    println!("  {}\n", crate::crypto::pretty_recovery_key(&e.store.keys().recovery_key()));
                }
                KeyCmd::Export { file, force } => {
                    let text = format!("{}\n", e.store.keys().recovery_key());
                    let write = if force { crate::util::write_atomic } else { crate::util::write_new };
                    match write(&file, text.as_bytes()) {
                        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                            bail!("{}", t!("{} 已存在。换个文件名，或加上 --force 覆盖", "{} already exists. Pick another name, or add --force to replace it", file.display()))
                        }
                        r => r.with_context(|| t!("写入失败：{}", "Couldn't write {}", file.display()))?,
                    }
                    e.confirm_recovery_key()?;
                    println!("{}", t!("✓ 已保存到 {}（请存到安全的地方）", "✓ Saved to {} (store it somewhere safe)", file.display()));
                }
                KeyCmd::Passphrase { passphrase_stdin } => set_passphrase(&mut e, passphrase_stdin)?,
                KeyCmd::Saved => {
                    e.confirm_recovery_key()?;
                    println!("{}", s("✓ 好的", "✓ Got it"));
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
                let me = if id == e.cfg.device_id { s("（这台）", " (this one)") } else { "" };
                let noun = en_sessions_u64(n);
                println!("{}", t!("{name}{me}  {os}  {n} 个会话  {}", "{name}{me}  {os}  {n} {noun}  {}", ago(updated)));
            }
            Ok(())
        }
        Cmd::Daemon => crate::web::run_daemon(),
        Cmd::Service { cmd } => service(cmd),
        Cmd::Web { no_open } => crate::web::run_foreground(!no_open),
        Cmd::Update { check, yes } => update(check, yes),
        Cmd::Mcp { cmd } => match cmd {
            None => crate::mcp::serve(),
            Some(McpCmd::Install { targets, dry_run }) => {
                let t = if targets.is_empty() { vec!["claude".into(), "codex".into()] } else { targets };
                for line in crate::mcp::install(&t, dry_run)? {
                    println!("{line}");
                }
                Ok(())
            }
        },
        #[cfg(feature = "tui")]
        Cmd::Tui => crate::tui::run(),
        #[cfg(not(feature = "tui"))]
        Cmd::Tui => bail!(s("这个版本没有终端界面，可以用 hibernut web 打开网页界面", "This build doesn't include the terminal UI. Use hibernut web instead.")),
        Cmd::Approve { id } => {
            let mut e = Engine::open()?;
            let pending = e.index.requests(true)?;
            let Some(id) = id else {
                if pending.is_empty() {
                    println!("{}", s("没有待确认的请求。", "No requests waiting."));
                }
                for r in pending {
                    println!("{}  {}  {}", r.id, r.summary, ago(r.created));
                }
                return Ok(());
            };
            let r = e.index.request(&id)?.context(s("找不到这个请求", "No such request"))?;
            println!("{}", t!("执行：{}", "Running: {}", r.summary));
            let out = crate::mcp::execute_request(&mut e, &r.id)?;
            println!("✓ {out}");
            Ok(())
        }
        Cmd::Deny { id } => {
            let e = Engine::open()?;
            let r = e.index.request(&id)?.context(s("找不到这个请求", "No such request"))?;
            e.index.set_request(&r.id, "denied", "")?;
            println!("{}", t!("已拒绝：{}", "Turned down: {}", r.summary));
            Ok(())
        }
    }
}

fn parse_agent(s: &str) -> Result<AgentKind> {
    AgentKind::parse(s).with_context(|| t!("不认识的工具 {s}（可选 claude / codex / agy）", "Unknown tool {s} (choose claude / codex / agy)"))
}

fn agent_mark(a: AgentKind) -> &'static str {
    match a {
        AgentKind::Claude => "C",
        AgentKind::Codex => ">",
        AgentKind::Agy => "A",
    }
}

fn state_tag(e: &Engine, r: &crate::index::SessionRow) -> String {
    match r.state {
        State::Local => s("活跃", "active").into(),
        State::Remote => t!("已归档（{}）", "archived ({})", e.device_label(&r.device)),
        _ => s("已归档", "archived").into(),
    }
}

fn resolve_version(e: &Engine, row: &crate::index::SessionRow, v: &str) -> Result<String> {
    let snaps = e.index.versions_of(&row.root, &row.session_id, &e.cfg.device_id)?;
    if let Ok(n) = v.parse::<usize>() {
        if n >= 1 && n <= snaps.len() && v.len() < 4 {
            return Ok(snaps[n - 1].id.clone());
        }
    }
    // One that was listed before may have a copy since, which is listed instead.
    let listed = |s: &crate::index::SnapshotRow| snaps.iter().find(|c| c.created == s.created).cloned();
    snaps
        .iter()
        .find(|s| s.id.starts_with(v))
        .cloned()
        .or(e.index.snapshots_of(&row.root, &row.session_id)?.iter().find(|s| s.id.starts_with(v)).and_then(listed))
        .map(|s| s.id)
        .context(s("找不到这个版本，运行 `hibernut versions` 查看可用版本", "Version not found. Run `hibernut versions` to list them."))
}

/// Before the first originals go: show the recovery key, and have the user
/// confirm that it's saved. `yes`: they did, by asking for no questions.
fn confirm_recovery_key(e: &mut Engine, yes: bool) -> Result<bool> {
    eprintln!("\n{}\n", recovery_key_intro());
    eprintln!("  {}\n", crate::crypto::pretty_recovery_key(&e.store.keys().recovery_key()));
    eprintln!(
        "{}",
        s(
            "归档会移除原文件。如果这台电脑坏了或丢了，要靠它或备份密码才能打开归档的会话。",
            "Archiving removes the original files. If this computer breaks or gets lost, only this key or the backup passphrase opens the archived sessions."
        )
    );
    if !yes && !confirm(s("已经把恢复密钥保存好了？", "Have you saved the recovery key?"))? {
        return Ok(false);
    }
    e.confirm_recovery_key()?;
    Ok(true)
}

/// `hibernut key passphrase`
fn set_passphrase(e: &mut Engine, from_stdin: bool) -> Result<()> {
    let pass = match prompt::given_passphrase(from_stdin)? {
        Some(p) => p,
        None if prompt::interactive() => prompt::new_passphrase()?,
        None => bail!("{}\n{}", KeyError::PassphraseNew, prompt::how_to_give()),
    };
    let changed = e.passphrase_set();
    let rep = e.set_passphrase(&pass)?;
    println!("{}", if changed { s("✓ 已修改备份密码", "✓ Backup passphrase changed") } else { s("✓ 已设置备份密码", "✓ Backup passphrase set") });
    for r in &rep {
        match &r.error {
            None => println!("  ✓ {}", r.destination),
            Some(why) => println!("{}", t!("  ✗ {}：{why}", "  ✗ {}: {why}", r.destination)),
        }
    }
    let failed = rep.iter().filter(|r| r.error.is_some()).count();
    anyhow::ensure!(
        failed == 0,
        "{}",
        t!(
            "有 {failed} 个备份位置还没有更新，那里仍然要用旧的备份密码。连接后，下次同步会自动更新",
            "{failed} backup location(s) still have the old passphrase. They get the new one at the next sync once they're connected"
        )
    );
    Ok(())
}

/// Add a backup location, asking for the passphrase if it needs one and none
/// came with the command.
fn add_destination(e: &mut Engine, d: Destination, given: Option<String>) -> Result<bool> {
    if given.is_some() || !prompt::interactive() {
        return e.add_destination(d, given.as_deref()).map_err(|err| match KeyError::of(&err) {
            Some(k @ (KeyError::PassphraseNew | KeyError::PassphraseExisting)) => anyhow::anyhow!("{k}\n{}", prompt::how_to_give()),
            _ => err,
        });
    }
    let mut pass: Option<String> = None;
    let mut tries = 0;
    loop {
        let err = match e.add_destination(d.clone(), pass.as_deref()) {
            Ok(joined) => return Ok(joined),
            Err(err) => err,
        };
        match KeyError::of(&err) {
            Some(KeyError::PassphraseNew) if tries == 0 => {
                println!(
                    "{}",
                    s(
                        "备份会加密保存。请设置一个备份密码：以后在其他电脑上打开这些备份时，要用它或恢复密钥。密码不会保存在任何地方，忘了无法找回。",
                        "Backups are encrypted. Set a backup passphrase: opening them on another computer takes it or your recovery key. It isn't stored anywhere, so hibernut can't tell you if you forget it."
                    )
                );
                pass = Some(prompt::new_passphrase()?);
            }
            Some(k @ (KeyError::PassphraseExisting | KeyError::PassphraseWrong)) if tries < 3 => {
                println!("{k}");
                let p = prompt::hidden(s("备份密码：", "Backup passphrase: "))?;
                anyhow::ensure!(!p.is_empty(), "{}", s("已取消", "Cancelled"));
                pass = Some(p);
            }
            _ => return Err(err),
        }
        tries += 1;
    }
}

fn recovery_key_intro() -> &'static str {
    s(
        "恢复密钥（有了它，不用备份密码也能打开你的备份。请存到这台电脑以外的安全地方，不要给别人）：",
        "Recovery key (it opens your backups without the passphrase. Keep it somewhere safe outside this computer, and don't share it):",
    )
}

/// Take the recovery key from the terminal or stdin and switch to it.
fn key_recover() -> Result<()> {
    let paths = Paths::resolve()?;
    use std::io::IsTerminal;
    if std::io::stdin().is_terminal() {
        eprint!("{}", s("输入恢复密钥：", "Enter your recovery key: "));
        let _ = std::io::stderr().flush();
    } else {
        #[cfg(unix)]
        {
            let mut pfd = libc::pollfd {
                fd: libc::STDIN_FILENO,
                events: libc::POLLIN,
                revents: 0,
            };
            // An open pipe that nobody writes to mustn't hang; a password
            // manager takes a while to be unlocked.
            // SAFETY: polling STDIN_FILENO with a stack pollfd.
            let ready = unsafe { libc::poll(&mut pfd, 1, 15_000) };
            if ready <= 0 {
                bail!(
                    "{}",
                    s(
                        "检测到非交互终端且未通过标准输入传入恢复密钥，请在终端交互运行或通过管道传入密钥。",
                        "Non-interactive stdin detected with no recovery key provided; pipe the recovery key on stdin or run interactively in a terminal."
                    )
                );
            }
        }
    }
    let mut buf = String::new();
    std::io::stdin().read_line(&mut buf)?;
    if buf.trim().is_empty() {
        bail!(
            "{}",
            s(
                "检测到非交互或空输入，未提供恢复密钥；请在终端交互运行或通过管道传入恢复密钥。",
                "No recovery key provided on stdin; run interactively in a terminal or pipe your recovery key on stdin."
            )
        );
    }
    Engine::recover(&paths, &buf)?;
    println!(
        "{}",
        crate::i18n::s(
            "✓ 恢复密钥已就绪。接着添加原来的备份位置（hibernut dest add …），就能看到所有会话。",
            "✓ Recovery key restored. Add your backup location (hibernut dest add …) to see your sessions."
        )
    );
    Ok(())
}

fn init() -> Result<()> {
    let paths = Paths::resolve()?;
    let mut e = Engine::open_at(paths)?;
    println!("{}", t!("hibernut 已就绪（{}）。", "hibernut is ready ({}).", e.cfg.device_name));
    let rep = e.scan(&progress)?;
    let o = e.overview()?;
    let found_noun = en_sessions(rep.found);
    println!(
        "{}",
        t!(
            "找到 {} 个会话，共 {}。",
            "Found {} {found_noun} ({} total).",
            rep.found,
            human_bytes(o.raw_bytes)
        )
    );
    for a in &o.agents {
        println!("{}", t!("  {} {}：{} 个，{}", "  {} {}: {}, {}", agent_mark(a.agent), a.name, a.sessions, human_bytes(a.raw)));
    }
    println!("\n{}", s("下一步：", "Next:"));
    println!("{}", s("  hibernut dest add folder <路径>   添加备份位置（移动硬盘、NAS…）", "  hibernut dest add folder <path>   add a backup location (external drive, NAS…)"));
    println!("{}", s("  hibernut backup                  立刻备份一次", "  hibernut backup                   back up now"));
    println!("{}", s("  hibernut service install         开机自动在后台备份", "  hibernut service install          back up in the background at login"));
    println!("{}", s("  hibernut web                     打开界面", "  hibernut web                      open the web UI"));
    e.save_config()?;
    Ok(())
}

fn usage(range: &str, agent: Option<&str>, by: &str, session: Option<&str>, limit: usize, json: bool) -> Result<()> {
    use crate::usage::{human_count as count, report, requests, Range, RequestFilter, Sum};
    let range = Range::parse(range)
        .with_context(|| t!("不认识的时间范围 {range}（可选 today、7d、30d、all）", "Unknown range {range} (choose today, 7d, 30d or all)"))?;
    let agent = agent.map(parse_agent).transpose()?;
    let mut e = Engine::open()?;
    if session.is_some() || by == "request" {
        e.scan(&progress)?; // ids and titles
    }
    e.scan_usage(&progress)?;
    let session = session.map(|s| e.resolve(s)).transpose()?.map(|r| r.key);
    if by == "request" {
        let f = RequestFilter { range: Some(range), agent, session, limit, ..Default::default() };
        let (list, total) = requests(&e.index, &f, crate::util::now_ms())?;
        if json {
            println!("{}", serde_json::to_string_pretty(&serde_json::json!({"items": list, "total": total}))?);
            return Ok(());
        }
        let right = |c: &str, w: usize| format!("{}{c}", " ".repeat(w.saturating_sub(crate::util::width(c))));
        let line = |at: &str, model: &str, cells: [&str; 5], title: &str| {
            let cells: String = cells.iter().map(|c| right(c, 10)).collect();
            println!("  {} {} {cells}  {}", crate::util::fit(at, 14), crate::util::fit(model, 26), crate::util::fit(title, 30).trim_end());
        };
        line(s("时间", "Time"), s("模型", "Model"), [s("输入", "Input"), s("输出", "Output"), s("缓存读取", "Cached"), s("耗时", "Took"), s("牌价", "Cost")], s("会话", "Session"));
        for r in &list {
            let at = chrono::DateTime::from_timestamp_millis(r.ts).map(|t| t.with_timezone(&chrono::Local).format("%m-%d %H:%M:%S").to_string());
            let model = [r.model.as_str(), r.effort.as_str()].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" ");
            let took = r.ms.map_or("—".to_string(), |ms| format!("{:.1}s", ms as f64 / 1000.0));
            let cost = if r.sum.unpriced_calls > 0 { "—".to_string() } else { format!("${:.4}", r.sum.cost) };
            let title = r.title.as_deref().unwrap_or(&r.session);
            line(&at.unwrap_or_default(), &model, [&count(r.sum.input), &count(r.sum.output), &count(r.sum.cache_read), &took, &cost], title);
        }
        println!();
        println!("{}", t!("  共 {total} 个请求，列出 {} 个。", "  Showing {} of {total}.", list.len()));
        return Ok(());
    }
    let r = report(&e.index, range, agent, session.as_deref(), crate::util::now_ms())?;
    if json {
        println!("{}", serde_json::to_string_pretty(&r)?);
        return Ok(());
    }
    if r.total.calls == 0 {
        println!("{}", s("这段时间没有 token 记录。", "No tokens recorded in this period."));
        return Ok(());
    }
    // "≥" when some of the calls have no known price.
    let money = |x: &Sum| match (x.unpriced_calls, x.calls) {
        (n, all) if n == all => "—".to_string(),
        (0, _) => format!("${:.2}", x.cost),
        _ => format!("≥${:.2}", x.cost),
    };
    let pct = |x: &Sum| format!("{:.0}%", x.hit_rate() * 100.0);
    let row = |name: &str, x: &Sum| {
        let cells = [count(x.input), count(x.output), count(x.cache_read), pct(x), x.calls.to_string(), money(x)];
        println!("  {} {}", crate::util::fit(name, 24), cells.iter().map(|c| format!("{c:>10}")).collect::<String>());
    };
    let right = |c: &str| format!("{}{c}", " ".repeat(10usize.saturating_sub(crate::util::width(c))));
    let head = [s("输入", "Input"), s("输出", "Output"), s("缓存读取", "Cached"), s("命中率", "Hit rate"), s("请求", "Requests"), s("牌价", "Cost")];
    println!("  {} {}", " ".repeat(24), head.iter().map(|c| right(c)).collect::<String>());
    match by {
        "tool" => r.agents.iter().for_each(|a| row(a.name, &a.sum)),
        "day" => {
            let format = match r.unit {
                "hour" => "%H:%M",
                "month" => "%Y-%m",
                _ => "%Y-%m-%d",
            };
            for b in r.buckets.iter().filter(|b| b.sum.calls > 0) {
                let at = chrono::DateTime::from_timestamp_millis(b.start).map(|t| t.with_timezone(&chrono::Local).format(format).to_string());
                row(&at.unwrap_or_default(), &b.sum);
            }
        }
        _ => r.models.iter().for_each(|m| row(if m.model.is_empty() { s("未知模型", "Unknown model") } else { &m.model }, &m.sum)),
    }
    row(s("合计", "Total"), &r.total);
    println!();
    println!("{}", s("  输入不含缓存读取。费用按各家 API 牌价估算，订阅用户不会真的付这笔钱。", "  Input leaves out cache reads. Cost is an estimate at API list prices, not what a subscription charges."));
    let unknown: Vec<&str> = r.models.iter().filter(|m| m.sum.unpriced_calls > 0 && !m.model.is_empty()).map(|m| m.model.as_str()).collect();
    if !unknown.is_empty() {
        println!("{}", t!("  没有牌价、未计入费用：{}", "  No list price, not in the cost: {}", unknown.join(s("、", ", "))));
    }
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
    let (here, here_noun, local_size) = (o.here, en_sessions_u64(o.here), human_bytes(o.local_bytes));
    let put_away = o.put_away_sessions;
    let archived_part = if put_away > 0 && o.freed_bytes > 0 {
        let freed = human_bytes(o.freed_bytes);
        t!("已归档 {put_away} 个会话（已释放 {freed}）", "{put_away} archived ({freed} freed)")
    } else {
        t!("已归档 {put_away} 个会话", "{put_away} archived")
    };
    println!(
        "{}",
        t!(
            "  活跃 {here} 个会话（{local_size}） · {archived_part}",
            "  {here} active {here_noun} ({local_size}) · {archived_part}"
        )
    );
    if let Ok(ms) = e.memory_status() {
        let mode = ms.mode.label();
        let sess_noun = en_sessions_u64(ms.total_sessions);
        let chunk_noun = if ms.total_chunks == 1 { "passage" } else { "passages" };
        let sess_summary = if ms.model_ready && ms.embedded_sessions < ms.indexed_sessions {
            t!(
                "{}/{} 个会话已建立语义索引（全文检索已就绪 {} 个）",
                "{}/{} semantically indexed ({} full-text ready)",
                ms.embedded_sessions,
                ms.total_sessions,
                ms.indexed_sessions
            )
        } else {
            t!(
                "{}/{} 个会话可检索",
                "{}/{} searchable {sess_noun}",
                ms.indexed_sessions,
                ms.total_sessions
            )
        };
        println!(
            "{}",
            t!(
                "  记忆：{sess_summary} · {} 段对话（{mode}）",
                "  Memory: {sess_summary} · {} {chunk_noun} ({mode})",
                ms.total_chunks
            )
        );
    }
    println!(
        "{}",
        t!(
            "  近 30 天用量：{} tokens · ≈ ${:.2}（{} 次请求）",
            "  30-day usage: {} tokens · ≈ ${:.2} ({} requests)",
            crate::usage::human_count(o.month_usage.tokens),
            o.month_usage.cost,
            o.month_usage.calls
        )
    );
    let policy = if o.auto_put_away_enabled {
        t!("自动归档已开启 · {} 天未打开", "Auto-archive on · {}d inactive", o.auto_put_away_days)
    } else {
        s("自动归档：已关闭", "Auto-archive: off").to_string()
    };
    let backup = if o.destinations.is_empty() {
        s("本地存储（未设外部备份盘）", "local store (no backup drive)").to_string()
    } else {
        let names = o.destinations.iter().map(|d| d.name.as_str()).collect::<Vec<_>>().join(s("、", ", "));
        let when = if o.last_backup > 0 { ago(o.last_backup) } else { s("还没同步", "not synced yet").into() };
        t!("备份盘：{names}（{when}）", "backup: {names} ({when})")
    };
    println!("  {policy} · {backup}");
    println!();
    for a in &o.agents {
        let put_away_tool = if a.archived > 0 {
            t!(" · 已归档 {} 个", " · {} archived", a.archived)
        } else {
            String::new()
        };
        println!(
            "{}",
            t!(
                "  {} {:<12} 活跃 {:>4} 个  {:>9}{put_away_tool}",
                "  {} {:<12} {:>4} active  {:>9}{put_away_tool}",
                agent_mark(a.agent),
                a.name,
                a.here,
                human_bytes(a.here_bytes)
            )
        );
    }
    let up = crate::update::cached(&e.paths);
    if up.available && e.cfg.check_updates {
        let (cur, new) = (up.current, up.latest);
        println!("{}", t!("\n  有新版本 {new}（当前 {cur}），运行 hibernut update 更新", "\n  hibernut {new} is out (you have {cur}). Run hibernut update"));
    }
    let problems: Vec<_> = o.destinations.iter().filter(|d| !d.error.is_empty()).collect();
    if !problems.is_empty() {
        println!();
    }
    for d in problems {
        println!("{}", t!("  ! {} 出错：{}", "  ! {} failed: {}", d.name, crate::util::clip(&d.error, 80)));
    }
    if o.pending_requests > 0 {
        println!(
            "{}",
            t!("\n  ! 有 {} 个 AI 请求等你确认：hibernut approve", "\n  ! {} AI requests waiting for approval: hibernut approve", o.pending_requests)
        );
    }
    if o.put_away_ready_sessions > 0 {
        let (n, days) = (o.put_away_ready_sessions, o.archive_days);
        let noun = en_sessions_u64(n);
        if o.put_away_ready_freed > 0 {
            let est = human_bytes(o.put_away_ready_freed);
            println!(
                "{}",
                t!(
                    "\n  有 {n} 个超过 {days} 天未打开的旧会话可归档（预计释放 {est}）：hibernut archive（随时用 hibernut restore <id> 恢复）",
                    "\n  {n} {noun} inactive for {days} days ready to archive (~{est} freed): hibernut archive (restore anytime with hibernut restore <id>)"
                )
            );
        } else {
            println!(
                "{}",
                t!(
                    "\n  有 {n} 个超过 {days} 天未打开的旧会话可归档：hibernut archive（随时用 hibernut restore <id> 恢复）",
                    "\n  {n} {noun} inactive for {days} days ready to archive: hibernut archive (restore anytime with hibernut restore <id>)"
                )
            );
        }
    }
    Ok(())
}

fn sync_print(e: &mut Engine) -> Result<()> {
    for r in e.sync_fully(&progress)? {
        let (damaged, newer) = (r.damaged, r.newer);
        match r.error {
            Some(err) => println!("{}", t!("  ✗ {}：{err}", "  ✗ {}: {err}", r.destination)),
            None => println!(
                "{}",
                t!(
                    "  ✓ {}：上传 {} 个（{}），获取 {} 个版本",
                    "  ✓ {}: uploaded {} ({}), fetched {} versions",
                    r.destination,
                    r.uploaded,
                    human_bytes(r.uploaded_bytes),
                    r.imported_snapshots
                )
            ),
        }
        if damaged > 0 {
            println!("    {}", crate::engine::damaged_text(damaged));
        }
        if newer > 0 {
            println!("    {}", crate::engine::newer_text(newer));
        }
    }
    Ok(())
}

fn print_settings(e: &Engine) {
    let c = &e.cfg;
    let onoff = |b: bool| if b { s("开", "on") } else { s("关", "off") };
    println!("device-name      {}", c.device_name);
    println!("{}", t!("auto-backup      {}（每 {} 分钟）", "auto-backup      {} (every {} min)", onoff(c.auto_backup), c.backup_interval_min));
    println!("old-after        {}d", c.old_after_days);
    println!(
        "auto-archive     {}",
        c.auto_archive_days.map(|d| t!("超过 {d} 天未打开自动归档", "archive after {d} days inactive")).unwrap_or(s("关（手动）", "off (manual)").into())
    );
    println!("put-away-mode    {}", c.put_away_mode.as_str());
    println!("compression      {}", c.compression_level);
    println!(
        "{}",
        t!(
            "retention        每天 {} / 每周 {} / 每月 {}",
            "retention        daily {} / weekly {} / monthly {}",
            c.retention.daily,
            c.retention.weekly,
            c.retention.monthly
        )
    );
    println!("agent.claude     {}", onoff(c.agents.claude));
    println!("agent.codex      {}", onoff(c.agents.codex));
    println!("agent.agy        {}", onoff(c.agents.agy));
    println!("ai               {}", onoff(c.ai.enabled));
    println!("ai-mask          {}", onoff(c.ai.mask_secrets));
    println!("web-port         {}", c.web.port);
    println!("paused           {}", onoff(c.paused));
    println!("language         {}", c.language);
    println!(
        "{}",
        s(
            "\n修改设置：hibernut settings <名称> <值>，例如 hibernut settings auto-archive 14d",
            "\nChange a setting: hibernut settings <name> <value>, e.g. hibernut settings auto-archive 14d"
        )
    );
}

fn dest(cmd: DestCmd) -> Result<()> {
    let mut e = Engine::open()?;
    match cmd {
        DestCmd::List => {
            if e.cfg.destinations.is_empty() {
                println!(
                    "{}",
                    s(
                        "还没有备份位置。用 `hibernut dest add folder <路径>` 添加（移动硬盘、NAS 都可以）。",
                        "No backup locations yet. Add one with `hibernut dest add folder <path>` (external drive or NAS works too)."
                    )
                );
            }
            for d in &e.cfg.destinations {
                let where_ = match &d.kind {
                    DestinationKind::Folder { path } => path.display().to_string(),
                    DestinationKind::Webdav { endpoint, .. } => endpoint.clone(),
                    DestinationKind::S3 { endpoint, bucket, .. } => format!("{endpoint}/{bucket}"),
                    DestinationKind::Gdrive { root, .. } => format!("Google Drive/{}", if root.is_empty() { "hibernut-store" } else { root }),
                };
                println!("{}  {}  {}", d.name, crate::backend::kind_label(&d.kind), where_);
            }
        }
        DestCmd::Remove { name } => {
            e.remove_destination(&name)?;
            println!("{}", t!("✓ 已移除 {name}（已有的备份文件会保留）", "✓ Removed {name} (existing backups are kept intact)"));
        }
        DestCmd::Add { kind, args, name, username, password, region, access_key_id, secret_access_key, root, client_id, client_secret, passphrase_stdin } => {
            let given = prompt::given_passphrase(passphrase_stdin)?;
            let arg = |i: usize, missing: &'static str| args.get(i).cloned().context(missing);
            let (default_name, k) = match kind.as_str() {
                "folder" | "dir" | "nas" => {
                    let p = PathBuf::from(arg(0, s("缺少文件夹路径", "Missing the folder path"))?);
                    let p = if p.is_absolute() { p } else { std::env::current_dir()?.join(p) };
                    let n = p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or(s("文件夹", "folder").into());
                    (n, DestinationKind::Folder { path: p })
                }
                "webdav" => (
                    "WebDAV".to_string(),
                    DestinationKind::Webdav {
                        endpoint: arg(0, s("缺少 WebDAV 地址，请提供 URL", "Missing WebDAV URL — provide the server URL"))?,
                        username: username.unwrap_or_default(),
                        password: password.unwrap_or_default(),
                        root: root.clone(),
                    },
                ),
                "s3" | "r2" | "oss" | "cos" => (
                    s("对象存储", "Object storage").to_string(),
                    DestinationKind::S3 {
                        endpoint: arg(0, s("缺少 endpoint，请提供服务地址", "Missing endpoint — provide the storage URL"))?,
                        bucket: arg(1, s("缺少 bucket", "Missing the bucket"))?,
                        region: region.unwrap_or_default(),
                        access_key_id: access_key_id.context(s("缺少 --access-key-id", "Missing --access-key-id"))?,
                        secret_access_key: secret_access_key.context(s(
                            "缺少 --secret-access-key（或环境变量 HIBERNUT_S3_SECRET）",
                            "Missing --secret-access-key (or set HIBERNUT_S3_SECRET)",
                        ))?,
                        root: root.clone(),
                    },
                ),
                "gdrive" | "google-drive" | "drive" => {
                    let cid = client_id.context(s(
                        "Google Drive 需要你自己的 OAuth 客户端：请传入 --client-id 和 --client-secret（见 README）",
                        "Google Drive needs your own OAuth client: pass --client-id and --client-secret (see README)",
                    ))?;
                    let secret = client_secret.context(s("缺少 --client-secret", "Missing --client-secret"))?;
                    // Signing in waits for the browser. Say what's missing before that.
                    if given.is_none() && !prompt::interactive() && !e.passphrase_set() {
                        bail!("{}\n{}", KeyError::PassphraseNew, prompt::how_to_give());
                    }
                    let token = crate::web::google_oauth(&cid, &secret)?;
                    ("Google Drive".to_string(), DestinationKind::Gdrive { refresh_token: token, client_id: cid, client_secret: secret, root: root.clone() })
                }
                k => bail!(t!("不支持的类型 {k}（可选 folder / webdav / s3 / gdrive）", "Unsupported type {k} (choose folder / webdav / s3 / gdrive)")),
            };
            let name = name.unwrap_or(default_name);
            anyhow::ensure!(
                !e.cfg.destinations.iter().any(|d| d.name == name),
                t!("已有叫 {name} 的备份位置，请用 --name 换个名字", "Backup location {name} already exists. Use --name to pick another.")
            );
            let d = Destination { name: name.clone(), kind: k };
            let joined = add_destination(&mut e, d, given)?;
            if joined {
                println!("{}", t!("✓ 已添加 {name}，发现之前的备份，正在读取…", "✓ Added {name}. Found existing backups — loading them…"));
            } else {
                println!("{}", t!("✓ 已添加 {name}，正在首次同步…", "✓ Added {name}. Starting initial sync…"));
            }
            let mut e = Engine::open()?;
            sync_print(&mut e)?;
        }
    }
    Ok(())
}

fn service(cmd: ServiceCmd) -> Result<()> {
    let exe = std::env::current_exe()?;
    let home = dirs::home_dir().context(s("找不到用户目录", "Can't find your home folder"))?;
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
                crate::util::write_atomic(&plist, body.as_bytes())?;
                // launchd would make a log that everyone can read.
                let _ = crate::util::private_file().append(true).create(true).open(&log);
                let _ = std::process::Command::new("launchctl").args(["unload", &plist.to_string_lossy()]).output();
                let st = std::process::Command::new("launchctl").args(["load", "-w", &plist.to_string_lossy()]).status()?;
                anyhow::ensure!(st.success(), s("launchctl load 失败，请检查系统日志或重试", "launchctl load failed — check system logs and retry"));
                println!("{}", t!("✓ 已设置开机自动运行（{}）", "✓ hibernut will now run in the background at login ({})", plist.display()));
            }
            ServiceCmd::Uninstall => {
                let _ = std::process::Command::new("launchctl").args(["unload", "-w", &plist.to_string_lossy()]).status();
                let _ = std::fs::remove_file(&plist);
                println!("{}", s("✓ 已取消开机自动运行", "✓ hibernut no longer starts at login"));
            }
            ServiceCmd::Status => {
                let out = std::process::Command::new("launchctl").args(["list", "com.hibernut.daemon"]).output()?;
                println!("{}", if out.status.success() { s("正在后台运行", "Running in the background") } else { s("没有在后台运行", "Not running in the background") });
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
                crate::util::write_atomic(&unit, body.as_bytes())?;
                let _ = std::process::Command::new("systemctl").args(["--user", "daemon-reload"]).status();
                let st = std::process::Command::new("systemctl").args(["--user", "enable", "--now", "hibernut.service"]).status()?;
                anyhow::ensure!(st.success(), s("systemctl --user enable 失败，请确认 systemd 用户服务可用", "systemctl --user enable failed — check systemd user services"));
                println!("{}", t!("✓ 已设置开机自动运行（{}）", "✓ hibernut will now run in the background at login ({})", unit.display()));
            }
            ServiceCmd::Uninstall => {
                let _ = std::process::Command::new("systemctl").args(["--user", "disable", "--now", "hibernut.service"]).status();
                let _ = std::fs::remove_file(&unit);
                println!("{}", s("✓ 已取消开机自动运行", "✓ hibernut no longer starts at login"));
            }
            ServiceCmd::Status => {
                let st = std::process::Command::new("systemctl").args(["--user", "is-active", "hibernut.service"]).status()?;
                println!("{}", if st.success() { s("正在后台运行", "Running in the background") } else { s("没有在后台运行", "Not running in the background") });
            }
        }
        Ok(())
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = (cmd, exe, home);
        bail!(s("这个系统请通过任务计划程序运行 `hibernut daemon`", "On this system, use Task Scheduler to run `hibernut daemon`"))
    }
}

fn parse_since_ms(since: Option<&str>) -> Result<Option<i64>> {
    let Some(raw) = since.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    match raw.to_ascii_lowercase().as_str() {
        "all" => Ok(None),
        "today" => Ok(Some(crate::util::now_ms() - 86_400_000)),
        _ => Ok(Some(crate::util::now_ms() - parse_duration_ms(raw)?)),
    }
}

fn sanitize_hit(h: &mut crate::memory::RecallHit) {
    h.title = crate::redact::mask(&crate::redact::strip_blobs(&h.title));
    h.text = crate::redact::mask(&crate::redact::strip_blobs(&h.text));
    for nb in &mut h.before {
        nb.text = crate::redact::mask(&crate::redact::strip_blobs(&nb.text));
    }
    for nb in &mut h.after {
        nb.text = crate::redact::mask(&crate::redact::strip_blobs(&nb.text));
    }
}

fn fmt_turn_range(start: u32, end: u32) -> String {
    match (start, end) {
        (0, 0) => String::new(),
        (a, b) if a == b || b == 0 => t!("第 {a} 轮", "turn {a}"),
        (0, b) => t!("第 {b} 轮", "turn {b}"),
        (a, b) => t!("第 {a}-{b} 轮", "turns {a}-{b}"),
    }
}

fn print_indented(prefix: &str, text: &str) {
    for line in text.trim().lines() {
        println!("{prefix}{line}");
    }
}

fn recall_cmd(
    query: &[String],
    agent: Option<&str>,
    project: Option<&str>,
    since: Option<&str>,
    limit: usize,
    neighbors: usize,
    json: bool,
) -> Result<()> {
    let q = query.join(" ");
    let q = q.trim();
    if q.is_empty() {
        bail!("{}", s("请输入要回忆的问题或关键词", "Enter a question or keywords to recall"));
    }
    let agent = agent.map(parse_agent).transpose()?;
    let since_ms = parse_since_ms(since)?;
    let mut e = Engine::open()?;
    if let Ok(st) = e.memory_status() {
        if st.total_chunks == 0 && !st.paused {
            if st.total_sessions == 0 {
                let _ = e.scan(&crate::engine::no_progress);
            }
            let _ = e.memory_backfill(Some(32), &crate::engine::no_progress);
        }
    }
    let rq = crate::memory::RecallQuery {
        query: q.to_string(),
        agent,
        project: project.map(str::trim).filter(|s| !s.is_empty()).map(str::to_string),
        since_ms,
        limit: limit.clamp(1, 50),
        neighbors: neighbors.min(3),
    };
    let mut res = e.recall(&rq)?;
    for h in &mut res.hits {
        sanitize_hit(h);
    }
    if json {
        println!("{}", serde_json::to_string_pretty(&res)?);
        return Ok(());
    }
    let mode_desc = match res.mode {
        crate::memory::RecallMode::Hybrid => s("语义 + 全文", "Semantic + Full-text"),
        crate::memory::RecallMode::Bm25 => s(
            "全文检索（运行 `hibernut memory enable` 启用本地双语语义理解）",
            "Full-text (run `hibernut memory enable` for local bilingual semantic search)",
        ),
    };
    if res.hits.is_empty() {
        println!("{}", t!("没有找到匹配的记忆片段（{mode_desc}）。", "No matching memory passages ({mode_desc})."));
        if res.indexed_sessions < res.total_sessions {
            let idx_noun = en_sessions_u64(res.total_sessions);
            println!(
                "{}",
                t!(
                    "  提示：已索引 {}/{} 个会话，可运行 `hibernut memory backfill` 建立更多记忆索引。",
                    "  Tip: {}/{} {idx_noun} indexed — run `hibernut memory backfill` to index more.",
                    res.indexed_sessions,
                    res.total_sessions
                )
            );
        }
        return Ok(());
    }
    let hit_noun = if res.hits.len() == 1 { "passage" } else { "passages" };
    println!(
        "{}",
        t!(
            "找到 {} 段匹配对话（{} · {} ms）",
            "Recalled {} verbatim {hit_noun} ({} · {} ms)",
            res.hits.len(),
            mode_desc,
            res.elapsed_ms
        )
    );
    for (i, h) in res.hits.iter().enumerate() {
        let when = chrono::DateTime::from_timestamp_millis(h.ts)
            .map(|dt| dt.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string())
            .unwrap_or_else(|| ago(h.ts));
        let proj = if h.project.is_empty() {
            s("无项目", "no project").to_string()
        } else {
            crate::util::tilde(std::path::Path::new(&h.project))
        };
        let turns = fmt_turn_range(h.turn_start, h.turn_end);
        let state_note = match h.state {
            State::Local => String::new(),
            State::Remote => format!(" · {}", t!("已归档（{}）", "Archived ({})", e.device_label(&h.device))),
            _ => format!(" · {}", s("已归档", "Archived")),
        };
        let turns_part = if turns.is_empty() { String::new() } else { format!(" · {turns}") };
        println!(
            "\n[{}] {} {} · {} · {} · {}{} · {:.2}{}",
            i + 1,
            agent_mark(h.agent),
            h.agent.name(),
            proj,
            when,
            agents::short_id(&h.session_id),
            turns_part,
            h.score,
            state_note
        );
        if !h.title.is_empty() {
            println!("    {}", h.title);
        }
        for nb in &h.before {
            let nt = fmt_turn_range(nb.turn_start, nb.turn_end);
            let head = if nt.is_empty() { s("上文", "before").to_string() } else { format!("{} · {nt}", s("上文", "before")) };
            println!("    ┌ [{head}]");
            print_indented("    │ ", &nb.text);
        }
        print_indented("    ┃ ", &h.text);
        for nb in &h.after {
            let nt = fmt_turn_range(nb.turn_start, nb.turn_end);
            let head = if nt.is_empty() { s("下文", "after").to_string() } else { format!("{} · {nt}", s("下文", "after")) };
            println!("    └ [{head}]");
            print_indented("    │ ", &nb.text);
        }
    }
    println!(
        "{}",
        t!(
            "\n查看完整会话：hibernut show {}",
            "\nRead full session: hibernut show {}",
            agents::short_id(&res.hits[0].session_id)
        )
    );
    Ok(())
}

fn memory_progress_fn(quiet: bool) -> impl Fn(&str, usize, usize, &str) + Sync {
    let last_step = std::sync::atomic::AtomicUsize::new(usize::MAX);
    move |stage: &str, done: usize, total: usize, detail: &str| {
        if quiet || total == 0 {
            return;
        }
        let is_bytes = matches!(stage, "download" | "model") && total > 10_000;
        let step = if is_bytes { done >> 18 } else { done };
        if done < total && step == last_step.swap(step, std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        let label = match stage {
            "download" | "model" => s("下载语义模型", "Downloading semantic model"),
            "embed" => s("建立语义索引", "Embedding sessions"),
            "index" | "memory" | "backfill" => s("建立全文索引", "Indexing sessions"),
            "rebuild" => s("重建记忆索引", "Rebuilding memory"),
            "scan" => s("扫描会话", "Scanning"),
            _ => s("建立记忆索引", "Indexing memory"),
        };
        let pct = ((done as f64 / total as f64) * 100.0).round().clamp(0.0, 100.0) as usize;
        let filled = (pct * 20) / 100;
        let bar = format!("{}{}", "█".repeat(filled), "░".repeat(20 - filled));
        let counts = if is_bytes {
            format!("{} / {}", human_bytes(done as u64), human_bytes(total as u64))
        } else {
            format!("{done}/{total}")
        };
        let extra = if detail.is_empty() { String::new() } else { format!(" · {}", crate::util::clip(detail, 28)) };
        eprint!("\r{label} [{bar}] {pct:>3}% ({counts}){extra}   ");
        if done >= total {
            eprintln!();
            last_step.store(usize::MAX, std::sync::atomic::Ordering::Relaxed);
        }
        let _ = std::io::stderr().flush();
    }
}

fn print_backfill_report(rep: &crate::memory::BackfillReport, rebuilt: bool) {
    let snoun = en_sessions(rep.indexed_sessions);
    let cnoun = if rep.chunks_written == 1 { "chunk" } else { "chunks" };
    if rebuilt {
        println!(
            "{}",
            t!(
                "✓ 已重建记忆索引：{} 个会话，{} 个片段（{}），剩余 {} 个待索引",
                "✓ Rebuilt memory index: {} {snoun}, {} {cnoun} ({}), {} remaining",
                rep.indexed_sessions,
                rep.chunks_written,
                rep.mode.label(),
                rep.remaining_sessions
            )
        );
    } else {
        println!(
            "{}",
            t!(
                "✓ 记忆索引已更新：新增/更新 {} 个会话，{} 个片段（{}），剩余 {} 个待索引",
                "✓ Indexed {} {snoun} ({} {cnoun}, {}), {} remaining",
                rep.indexed_sessions,
                rep.chunks_written,
                rep.mode.label(),
                rep.remaining_sessions
            )
        );
    }
    for (k, err) in rep.failed.iter().take(10) {
        println!("{}", t!("  ! {k}：{err}", "  ! {k}: {err}"));
    }
}

fn memory_status_cmd(json: bool) -> Result<()> {
    let e = Engine::open()?;
    let st = e.memory_status()?;
    if json {
        println!("{}", serde_json::to_string_pretty(&st)?);
        return Ok(());
    }
    println!("{}", t!("hibernut 记忆索引 · {}", "hibernut memory · {}", st.mode.label()));
    println!();
    let model_state = if st.test_embedder {
        s("测试向量器已启用", "test embedder active").to_string()
    } else if st.model_downloaded {
        t!("已就绪（{}，{}）", "ready ({}, {})", st.model_name, human_bytes(st.model_bytes))
    } else {
        t!("未下载（{}，运行 `hibernut memory enable` 下载到本地）", "not downloaded ({} — run `hibernut memory enable`)", st.model_name)
    };
    println!("{}", t!("  向量模型：{model_state}", "  Embedding model: {model_state}"));
    if !st.model_dir.is_empty() && st.model_downloaded {
        println!("{}", t!("  模型目录：{}", "  Model path:      {}", crate::util::tilde(std::path::Path::new(&st.model_dir))));
    }
    let total_noun = en_sessions_u64(st.total_sessions);
    println!(
        "{}",
        t!(
            "  全文索引：{} / {} 个会话",
            "  Full-text index: {} / {} {total_noun}",
            st.indexed_sessions,
            st.total_sessions
        )
    );
    if st.model_ready {
        println!(
            "{}",
            t!(
                "  语义索引：{} / {} 个会话（待处理 {}）",
                "  Semantic index:  {} / {} {total_noun} ({} pending)",
                st.embedded_sessions,
                st.total_sessions,
                st.pending_sessions
            )
        );
    } else if st.pending_sessions > 0 {
        let pend_noun = en_sessions_u64(st.pending_sessions);
        println!(
            "{}",
            t!(
                "  待索引会话：{} 个",
                "  Pending:         {} {pend_noun}",
                st.pending_sessions
            )
        );
    }
    println!(
        "{}",
        t!(
            "  记忆片段：{} 个（含向量 {} 个）· 占用 {}",
            "  Chunks:          {} ({} embedded) · {}",
            st.total_chunks,
            st.embedded_chunks,
            human_bytes(st.index_bytes)
        )
    );
    if st.synced_packs > 0 {
        println!("{}", t!("  加密同步包：{} 个", "  Encrypted packs: {}", st.synced_packs));
    }
    if st.paused {
        println!("{}", s("  状态：已暂停", "  State:           paused"));
    }
    if !st.model_ready {
        println!(
            "\n{}",
            s(
                "  提示：当前已支持关键词与代码标识符检索；运行 `hibernut memory enable` 可启用中英双语语义回忆（模型本地运行，会话不外发）。",
                "  Tip: Keyword & code recall works now. Run `hibernut memory enable` for local bilingual semantic recall (runs 100% locally)."
            )
        );
    } else if st.pending_sessions > 0 {
        println!(
            "\n{}",
            s(
                "  提示：运行 `hibernut memory backfill` 可继续索引剩余旧会话。",
                "  Tip: Run `hibernut memory backfill` to index remaining sessions."
            )
        );
    }
    Ok(())
}

fn memory_cmd(cmd: Option<MemoryCmd>, top_json: bool) -> Result<()> {
    match cmd {
        None => memory_status_cmd(top_json),
        Some(MemoryCmd::Status { json }) => memory_status_cmd(json || top_json),
        Some(MemoryCmd::Download { json }) => {
            let json = json || top_json;
            let mut e = Engine::open()?;
            let prog = memory_progress_fn(json);
            let dl = e.memory_download_model(&prog)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&dl)?);
                return Ok(());
            }
            if dl.cached {
                println!(
                    "{}",
                    t!(
                        "✓ 本地向量模型已存在：{}（{}）",
                        "✓ Local embedding model already downloaded: {} ({})",
                        dl.model_id,
                        crate::util::tilde(std::path::Path::new(&dl.model_dir))
                    )
                );
            } else {
                println!(
                    "{}",
                    t!(
                        "✓ 已下载本地向量模型 {}（{}）→ {}",
                        "✓ Downloaded local embedding model {} ({}) → {}",
                        dl.model_id,
                        human_bytes(dl.total_bytes.max(dl.bytes_downloaded)),
                        crate::util::tilde(std::path::Path::new(&dl.model_dir))
                    )
                );
            }
            Ok(())
        }
        Some(MemoryCmd::Enable { limit, json }) => {
            let json = json || top_json;
            let mut e = Engine::open()?;
            let prog = memory_progress_fn(json);
            let dl = e.memory_download_model(&prog)?;
            let bf = match limit {
                Some(0) => None,
                other => {
                    e.scan(&prog)?;
                    Some(e.memory_backfill(other, &prog)?)
                }
            };
            if json {
                println!("{}", serde_json::to_string_pretty(&serde_json::json!({"download": dl, "backfill": bf}))?);
                return Ok(());
            }
            println!(
                "{}",
                t!(
                    "✓ 本地向量模型已启用：{}（{}）",
                    "✓ Local embedding model ready: {} ({})",
                    dl.model_id,
                    crate::util::tilde(std::path::Path::new(&dl.model_dir))
                )
            );
            if let Some(rep) = &bf {
                print_backfill_report(rep, false);
            }
            Ok(())
        }
        Some(MemoryCmd::Backfill { limit, json }) => {
            let json = json || top_json;
            let mut e = Engine::open()?;
            let prog = memory_progress_fn(json);
            e.scan(&prog)?;
            let rep = e.memory_backfill(limit, &prog)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&rep)?);
                return Ok(());
            }
            print_backfill_report(&rep, false);
            Ok(())
        }
        Some(MemoryCmd::Rebuild { json }) => {
            let json = json || top_json;
            let mut e = Engine::open()?;
            let prog = memory_progress_fn(json);
            e.scan(&prog)?;
            let rep = e.memory_rebuild(&prog)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&rep)?);
                return Ok(());
            }
            print_backfill_report(&rep, true);
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_help_and_memory_subcommands_build_cleanly() {
        crate::i18n::set("zh");
        let mut zh = cli_command();
        let zh_help = zh.render_help().to_string();
        zh.debug_assert();
        assert!(zh_help.contains("restore") && !zh_help.contains("\n  wake "), "wake must be hidden in zh --help:\n{zh_help}");
        crate::i18n::set("en");
        let mut en = cli_command();
        let en_help = en.render_help().to_string();
        en.debug_assert();
        assert!(en_help.contains("restore") && !en_help.contains("\n  wake "), "wake must be hidden in en --help:\n{en_help}");

        let parsed = Cli::try_parse_from([
            "hibernut",
            "recall",
            "--agent",
            "claude",
            "--project",
            "hibernut",
            "--since",
            "30d",
            "--limit",
            "5",
            "--neighbors",
            "2",
            "--json",
            "why",
            "zstd",
        ])
        .expect("recall args parse");
        match parsed.cmd {
            Some(Cmd::Recall { query, agent, project, since, limit, neighbors, json }) => {
                assert_eq!(query, vec!["why", "zstd"]);
                assert_eq!(agent.as_deref(), Some("claude"));
                assert_eq!(project.as_deref(), Some("hibernut"));
                assert_eq!(since.as_deref(), Some("30d"));
                assert_eq!(limit, 5);
                assert_eq!(neighbors, 2);
                assert!(json);
            }
            _ => panic!("expected Recall"),
        }

        assert!(Cli::try_parse_from(["hibernut", "memory"]).is_ok());
        assert!(Cli::try_parse_from(["hibernut", "memory", "status", "--json"]).is_ok());
        assert!(Cli::try_parse_from(["hibernut", "memory", "enable", "--limit", "10"]).is_ok());
        assert!(Cli::try_parse_from(["hibernut", "memory", "download"]).is_ok());
        assert!(Cli::try_parse_from(["hibernut", "memory", "backfill", "--limit", "25"]).is_ok());
        assert!(Cli::try_parse_from(["hibernut", "memory", "rebuild"]).is_ok());
        assert!(Cli::try_parse_from(["hibernut", "wake", "2c81d0e4", "--project-dir", "/tmp/proj", "--json"]).is_ok());
        assert!(Cli::try_parse_from(["hibernut", "restore", "2c81d0e4", "--dry-run"]).is_ok());
        assert!(Cli::try_parse_from(["hibernut", "archive", "--dry-run"]).is_ok());
        assert!(Cli::try_parse_from(["hibernut", "put-away", "--dry-run"]).is_ok());

        assert!(Cli::try_parse_from(["hibernut", "dest", "add", "folder", "/tmp/x", "--passphrase-stdin"]).is_ok());
        assert!(Cli::try_parse_from(["hibernut", "key", "export", "/tmp/x", "--force"]).is_ok());
        assert!(Cli::try_parse_from(["hibernut", "key", "recover"]).is_ok());
        assert!(Cli::try_parse_from(["hibernut", "key", "passphrase", "--passphrase-stdin"]).is_ok());
        // A passphrase on the command line would end up in the shell's history.
        for args in [vec!["dest", "add", "folder", "/tmp/x", "--passphrase", "p"], vec!["key", "passphrase", "p"], vec!["key", "passphrase", "--passphrase", "p"]] {
            assert!(Cli::try_parse_from(["hibernut"].into_iter().chain(args)).is_err());
        }
    }
}
