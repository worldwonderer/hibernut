//! The `hibernut` command line. Also run by the desktop app when it is started
//! under the name `hibernut` (one binary in the app bundle, not two).

use anyhow::{bail, Context, Result};
use clap::{Arg, ArgAction, Command, CommandFactory, FromArgMatches, Parser, Subcommand};
use crate::agents::AgentKind;
use crate::config::{Destination, DestinationKind, Paths};
use crate::crypto::KeyError;
use crate::engine::{Engine, PathGone};
use crate::i18n::s;
use crate::index::State;
use crate::prompt;
use crate::t;
use crate::util::{ago, human_bytes, parse_duration_ms};
use sessions::{sync_print, Partly};
use std::io::Write;
use std::path::PathBuf;

mod sessions;
pub(crate) use sessions::folder_arg;

#[derive(Parser)]
#[command(name = "hibernut", version, about = "Archive old AI coding sessions, recall verbatim passages, and track token usage.")]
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
    /// Tokens used, by model, tool or day, with the estimated API cost
    Usage {
        /// today, 7d, 30d (any number of days) or all
        #[arg(long, default_value = "30d")]
        range: String,
        /// Only this tool: claude, codex or agy
        #[arg(long)]
        agent: Option<String>,
        /// One line per model, tool, day (hours for today; hours, days or months for all, by how long that is) or single request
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
        #[arg(long, conflicts_with = "can_archive")]
        archived: bool,
        /// Only what `hibernut archive` would archive now (not modified for 30 days by default)
        #[arg(long)]
        can_archive: bool,
        /// Only sessions from this computer (its id or name, see `hibernut devices`)
        #[arg(long)]
        device: Option<String>,
        /// Only sessions from this account
        #[arg(long)]
        account: Option<String>,
        /// Only sessions that match these words
        #[arg(long, short)]
        query: Option<String>,
        /// Show at most this many (default: 30 on screen, all with --json)
        #[arg(long)]
        limit: Option<usize>,
        /// Show all of them
        #[arg(long, conflicts_with = "limit")]
        all: bool,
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
    /// Search what was said in all sessions (including archived ones and other computers')
    ///
    /// Looks in titles and in what you and the AI wrote, not in tool calls and
    /// their output. `recall` also looks there, in shortened form.
    Search {
        /// Words to look for, all of them. An exact phrase: '"like this"'
        query: Vec<String>,
        /// Show at most this many
        #[arg(long, default_value_t = 20)]
        limit: usize,
        /// Print JSON
        #[arg(long)]
        json: bool,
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
        /// Attach this many neighboring passages before and after each hit (0-3)
        #[arg(long, default_value_t = 1)]
        neighbors: usize,
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
    /// Semantic search: the local embedding model and the search index
    Semantic {
        /// Print JSON
        #[arg(long)]
        json: bool,
        #[command(subcommand)]
        cmd: Option<SemanticCmd>,
    },
    /// Archive old sessions: compress/back up and verify, then remove originals; restore anytime
    Archive {
        /// Sessions to archive (leave out for all that are old enough)
        ids: Vec<String>,
        /// Sessions not modified for this long, e.g. 30d or 14d (default: the old-after setting)
        #[arg(long)]
        older_than: Option<String>,
        /// Only this tool: claude, codex or agy
        #[arg(long)]
        agent: Option<String>,
        /// Only sessions from this computer (its id or name); others can't be archived here
        #[arg(long)]
        device: Option<String>,
        /// Only sessions from this account
        #[arg(long)]
        account: Option<String>,
        /// Only sessions that match these words
        #[arg(long, short)]
        query: Option<String>,
        /// Archive at most this many: the first ones `hibernut sessions --can-archive` lists
        #[arg(long)]
        limit: Option<usize>,
        /// With --limit: the largest ones first
        #[arg(long)]
        by_size: bool,
        /// Offload to backup locations instead of keeping a compressed copy here
        #[arg(long = "move")]
        move_away: bool,
        /// With --move: offload every locally compressed archived session
        #[arg(long, requires = "move_away", conflicts_with_all = ["ids", "older_than", "agent", "device", "account", "query", "limit"])]
        hibernated: bool,
        /// Show what would happen without doing it
        #[arg(long)]
        dry_run: bool,
        /// Don't ask before going ahead
        #[arg(long, short)]
        yes: bool,
        /// Print JSON (needs --yes or --dry-run in a script)
        #[arg(long)]
        json: bool,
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
        /// The project moved: OLD_PATH=NEW_PATH (a folder above it works too)
        #[arg(long)]
        map: Option<String>,
        /// Project folder on this computer, if the original folder moved
        #[arg(long, conflicts_with = "map")]
        project_dir: Option<String>,
        /// Overwrite a different version already here (it is backed up first)
        #[arg(long)]
        force: bool,
        /// Show what would happen without doing it
        #[arg(long)]
        dry_run: bool,
        /// Print JSON
        #[arg(long)]
        json: bool,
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
        /// Only the first request and the latest messages, short enough to paste into another tool
        #[arg(long, conflicts_with_all = ["tools", "no_mask"])]
        brief: bool,
    },
    /// Backup locations (drive or NAS folder, WebDAV, S3/R2, Google Drive)
    Dest {
        #[command(subcommand)]
        cmd: DestCmd,
    },
    /// Sync with all backup locations
    Sync {
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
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
    Devices {
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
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
enum SemanticCmd {
    /// Show how much is indexed and the state of the local embedding model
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
    /// Rebuild the search index from scratch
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
const DEVICE_ZH: (&str, &str) = ("device", "只看这台电脑的（id 或名字，见 `hibernut devices`）");

const CMD_ZH: HelpZh = &[
    ("init", "第一次使用：找到会话，告诉你下一步", &[]),
    ("status", "一眼看懂：多少会话、占多大、能释放多少", &[JSON_ZH]),
    (
        "usage",
        "Token 用量统计：按模型、工具或日期汇总，并给出 API 估算费用",
        &[
            ("range", "today、7d、30d（任意天数）或 all"),
            AGENT_ZH,
            ("by", "按 model（模型）、tool（工具）、day（日期；today 按小时，all 视时间长短按小时、天或月）或 request（逐个请求）分行"),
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
            ("can_archive", "只看 `hibernut archive` 现在会归档的旧会话（默认 30 天未修改）"),
            DEVICE_ZH,
            ("account", "只看这个账号的"),
            ("query", "只看包含这些词的"),
            ("limit", "最多显示多少个（默认屏幕上 30 个，--json 时全部）"),
            ("all", "全部显示"),
            ("by_size", "按大小排序"),
            JSON_ZH,
        ],
    ),
    (
        "show",
        "查看一个会话的对话内容",
        &[("id", "会话 id（前几位就够）"), ("tools", "显示工具调用"), ("version", "看某个历史版本（`hibernut versions` 里的序号或 id）")],
    ),
    ("search", "搜索所有会话（包括已归档的、其他电脑的）", &[("query", "要找的词，每个都要出现；整句按原文找写成 '\"这样\"'"), ("limit", "最多显示多少个"), JSON_ZH]),
    (
        "recall",
        "搜索历史对话中的技术决策、报错修复与配置记录（含已归档会话）",
        &[
            ("query", "要搜索的问题、决策主题、代码标识符或报错信息"),
            AGENT_ZH,
            ("project", "只看项目路径包含这段文字的会话"),
            ("since", "只看最近这段时间，例如 30d、7d、12h"),
            ("limit", "最多显示多少处相关内容"),
            ("neighbors", "每条结果前后各附带几段相邻内容（0-3）"),
            JSON_ZH,
        ],
    ),
    ("semantic", "语义搜索：本地双语向量模型与搜索索引", &[JSON_ZH]),
    (
        "archive",
        "归档旧会话：先压缩校验（或存入备份位置），再移除原文件；随时可恢复",
        &[
            ("ids", "要归档的会话 id（不填则归档所有够旧的）"),
            ("older_than", "多久未修改，例如 30d、14d（默认按 old-after 设置）"),
            AGENT_ZH,
            ("device", "只看这台电脑的（id 或名字）；其他电脑上的会话不能在这里归档"),
            ("account", "只看这个账号的"),
            ("query", "只看包含这些词的"),
            ("limit", "最多归档多少个：按 `hibernut sessions --can-archive` 列出的顺序"),
            ("by_size", "配合 --limit：从最大的开始"),
            ("move_away", "归档至外部备份位置并释放本机全部空间"),
            ("hibernated", "配合 --move：把已压缩在本机的归档会话全部移到备份位置"),
            DRY_RUN_ZH,
            YES_ZH,
            ("json", "输出 JSON（在脚本里要加 --yes 或 --dry-run）"),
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
            ("map", "项目换了位置：旧路径=新路径（也可以是它的上级目录）"),
            ("project_dir", "项目在这台电脑上的目录（原目录不存在时指定）"),
            ("force", "覆盖本机已有的不同版本（会先备份）"),
            DRY_RUN_ZH,
            JSON_ZH,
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
        &[("id", "会话 id"), ("out", "写到这个文件，而不是显示在屏幕上"), ("tools", "包含工具调用"), ("no_mask", "不隐藏 API 密钥、token 等敏感信息"), ("brief", "只要最早的提问和最近的消息，长度适合贴到别的工具里")],
    ),
    ("dest", "备份位置（移动硬盘或 NAS 文件夹 / WebDAV / S3、R2 / Google Drive）", &[]),
    ("sync", "和所有备份位置同步", &[JSON_ZH]),
    ("prune", "按保留策略清理旧版本，回收空间", &[DRY_RUN_ZH]),
    ("verify", "检查备份是否完整", &[("deep", "逐块解密校验（较慢）")]),
    ("reindex", "从备份重建本机索引", &[]),
    ("key", "恢复密钥", &[]),
    ("settings", "查看或修改设置", &[("key", "设置名称（不填则列出全部）"), ("value", "新的值")]),
    ("devices", "有哪些电脑", &[JSON_ZH]),
    ("daemon", "后台运行：定时备份、同步、自动归档，并提供网页界面", &[]),
    ("service", "开机自动运行", &[]),
    ("web", "打开网页界面", &[("no_open", "不自动打开浏览器")]),
    ("mcp", "MCP 服务（给 AI 用）；`hibernut mcp install claude codex` 注册", &[]),
    ("tui", "终端界面", &[]),
    ("approve", "同意 AI 发来的请求（不填 id 则列出待确认的）", &[("id", "请求 id")]),
    ("deny", "拒绝 AI 发来的请求", &[("id", "请求 id")]),
    ("update", "把 hibernut 更新到最新版本", &[("check", "只检查，不安装"), ("yes", "安装前不再询问")]),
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

const SEMANTIC_ZH: HelpZh = &[
    ("status", "查看搜索索引进度与本地向量模型状态", &[JSON_ZH]),
    ("enable", "下载本地双语向量模型并建立语义索引", &[("limit", "本次最多索引多少个会话（默认全部；0 表示只下载模型）"), JSON_ZH]),
    ("download", "下载本地双语向量模型（缓存在本机，离线运行）", &[JSON_ZH]),
    ("backfill", "增量建立搜索索引（可限制单次会话数）", &[("limit", "本次最多索引多少个会话"), JSON_ZH]),
    ("rebuild", "从头重建本机搜索索引", &[JSON_ZH]),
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
        .mut_subcommand("semantic", |c| apply_zh(c, SEMANTIC_ZH));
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
    let json = cli.cmd.as_ref().is_some_and(wants_json);
    let mut done = run(cli);
    if let Err(e) = &done {
        // Scanning already makes up for a damaged index; not every command scans.
        match crate::config::Paths::resolve().and_then(|p| Engine::mended(&p, e)) {
            Ok(true) => done = Cli::from_arg_matches(&matches).map_err(Into::into).and_then(run),
            Ok(false) => {}
            Err(e) => done = Err(e),
        }
    }
    if let Err(e) = done {
        let e = crate::config::Paths::resolve().ok().and_then(|p| crate::engine::no_access(&p, &e)).unwrap_or(e);
        // Whoever reads JSON gets some also when it fails. A report that says
        // what failed was printed already.
        if json && !e.is::<Partly>() {
            println!("{}", serde_json::to_string_pretty(&sessions::error_json(&e)).unwrap_or_default());
        }
        if !json && e.is::<Partly>() {
            eprintln!("✗ {}", s("没有全部完成，原因见上", "Not everything worked; see above"));
        } else if let Some(g) = e.downcast_ref::<PathGone>() {
            eprintln!("✗ {g}");
        } else {
            eprintln!("✗ {e:#}");
        }
        std::process::exit(1);
    }
}

/// Commands that promise JSON on stdout whatever happens.
fn wants_json(cmd: &Cmd) -> bool {
    match cmd {
        Cmd::Status { json }
        | Cmd::Backup { json }
        | Cmd::Sessions { json, .. }
        | Cmd::Search { json, .. }
        | Cmd::Archive { json, .. }
        | Cmd::Restore { json, .. }
        | Cmd::Wake { json, .. }
        | Cmd::Sync { json }
        | Cmd::Devices { json }
        | Cmd::Usage { json, .. }
        | Cmd::Recall { json, .. }
        | Cmd::Semantic { json, cmd: None } => *json,
        Cmd::Semantic { json, cmd: Some(cmd) } => {
            *json
                || match cmd {
                    SemanticCmd::Status { json }
                    | SemanticCmd::Enable { json, .. }
                    | SemanticCmd::Download { json }
                    | SemanticCmd::Backfill { json, .. }
                    | SemanticCmd::Rebuild { json } => *json,
                }
        }
        _ => false,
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
        "embed" => s("建立语义索引", "Embedding passages"),
        "index" | "backfill" => s("建立搜索索引", "Indexing sessions"),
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

fn at_terminal() -> bool {
    std::io::IsTerminal::is_terminal(&std::io::stdin())
}

/// For what only the user may do, never an AI tool that runs commands for them.
/// It says so itself (`util::run_by_ai`); `terminal`: nor anything else without
/// a terminal. An accident is prevented this way, not malice: whoever may read
/// the user's files can also read the key.
fn only_the_user(terminal: bool) -> Result<()> {
    if !crate::util::run_by_ai() && (at_terminal() || !terminal) {
        return Ok(());
    }
    Err(crate::archive::why(
        "only_the_user",
        s(
            "这一步只能由用户本人来做：在 hibernut 窗口里，或者在自己的终端里运行这条命令。由 AI 工具打开的终端不算，请新开一个。",
            "Only the user can do this: in the hibernut window, or by running this command in their own terminal. One that an AI tool opened doesn't count; open a new one.",
        ),
    ))
}

fn confirm(q: &str) -> Result<bool> {
    if !at_terminal() {
        bail!(
            "{}",
            s(
                "没有执行：这一步需要用户确认，但这里没有终端可以问。请用户在自己的终端里运行；自己写的脚本可以加 --yes（-y）。",
                "Nothing was done: this needs the user's yes, and there is no terminal to ask in. The user can run it in their own terminal, or with --yes (-y) in a script of theirs."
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
    if crate::util::run_by_ai() && !matches!(cli.cmd, Some(Cmd::Mcp { .. })) {
        let paths = crate::config::Paths::resolve()?;
        if paths.config_file.exists() && !crate::config::Config::load_or_init(&paths)?.ai.enabled {
            return Err(crate::archive::why("ai_access_off", crate::mcp::access_off()));
        }
    }
    let Some(cmd) = cli.cmd else {
        return status(false);
    };
    match cmd {
        // Both choose when sessions are archived.
        Cmd::Init => only_the_user(false).and_then(|()| init()),
        Cmd::Status { json } => status(json),
        Cmd::Usage { range, agent, by, session, limit, json } => usage(&range, agent.as_deref(), &by, session.as_deref(), limit, json),
        Cmd::Backup { json } => sessions::backup(json),
        Cmd::Sessions { agent, archived, can_archive, device, account, query, limit, all, by_size, json } => {
            sessions::sessions(sessions::Pick { agent, device, account, query, limit, by_size }, archived, can_archive, all, json)
        }
        Cmd::Show { id, tools, version } => {
            let mut e = Engine::open()?;
            let row = e.resolve_new(&id, &progress)?;
            let version = version.map(|v| resolve_version(&e, &row, &v)).transpose()?;
            let (row, parsed) = e.conversation(&row.key, version.as_deref())?;
            let hide = |t: &str| crate::redact::for_output(t, e.cfg.ai.mask_secrets);
            println!("{} · {} · {}", hide(&row.meta.title), row.agent.name(), hide(&row.meta.project));
            println!("{}", "─".repeat(60));
            let opts = |first| crate::transcript::RenderOpts { tools: true, clip: 0, hide: e.cfg.ai.mask_secrets, first };
            let md = crate::transcript::to_markdown(&row.meta.title, &[], opts(0));
            let md = crate::transcript::with_note(md, parsed.missing(tools));
            println!("{}", crate::transcript::with_note(md, e.continues_text(&row, e.cfg.ai.mask_secrets)).trim_end());
            let mut shortened = 0;
            for (i, t) in parsed.turns.iter().enumerate().filter(|(_, t)| tools || t.role != crate::transcript::Role::Tool) {
                let (head, body) = crate::mcp::message(t, opts(i));
                let part = crate::mcp::beginning(&body, 2000);
                println!("\n{head}\n\n{part}{}", if part.len() < body.len() { "…" } else { "" });
                if part.len() < body.len() {
                    let more = body[part.len()..].chars().count();
                    println!("{}", t!("[还有 {more} 个字符]", "[{more} more characters]"));
                    shortened += 1;
                }
            }
            if shortened > 0 {
                let ids = e.short_ids()?;
                // An export is of the latest version.
                let all = if version.is_none() { t!("，全文请运行：hibernut export {}", ". For all of it: hibernut export {}", ids.of(&row.session_id)) } else { String::new() };
                println!("{}", t!("\n有 {shortened} 条长消息只显示了开头{all}", "\nLong messages shown only in part: {shortened}{all}"));
            }
            Ok(())
        }
        Cmd::Search { query, limit, json } => sessions::search(&query, limit, json),
        Cmd::Recall { query, agent, project, since, limit, neighbors, json } => {
            recall_cmd(&query, agent.as_deref(), project.as_deref(), since.as_deref(), limit, neighbors, json)
        }
        Cmd::Semantic { json, cmd } => semantic_cmd(cmd, json),
        Cmd::Archive { ids, older_than, agent, device, account, query, limit, by_size, move_away, hibernated, dry_run, yes, json } => {
            let pick = sessions::Pick { agent, device, account, query, limit, by_size };
            sessions::archive(sessions::ArchiveArgs { ids, older_than, pick, move_away, hibernated, dry_run, yes, json })
        }
        Cmd::Delete { ids, yes } => {
            let mut e = Engine::open()?;
            let mut rows: Vec<crate::index::SessionRow> = vec![];
            for id in &ids {
                let row = e.resolve_new(id, &progress)?;
                if rows.iter().all(|r| r.key != row.key) {
                    rows.push(row);
                }
            }
            for r in &rows {
                println!("  {}  {}", r.session_id, crate::util::short(&r.meta.title, 60));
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
            only_the_user(false)?;
            if !yes && !confirm(&prompt)? {
                return Ok(());
            }
            let keys: Vec<String> = rows.iter().map(|r| r.key.clone()).collect();
            let rep = e.delete(&keys, &progress)?;
            let dn = rep.deleted.len();
            let dnoun = en_sessions(dn);
            if dn == 0 {
                println!("{}", s("✗ 没有删除任何会话。", "✗ Nothing was deleted."));
            } else if rep.freed > 0 {
                println!(
                    "{}",
                    t!("✓ 已删除 {dn} 个会话，本机释放 {}", "✓ Deleted {dn} {dnoun}, freeing {} locally", human_bytes(rep.freed))
                );
            } else {
                println!("{}", t!("✓ 已删除 {dn} 个会话", "✓ Deleted {dn} {dnoun}"));
            }
            let name = |k: &String| rows.iter().find(|r| r.key == *k).map_or(k.clone(), |r| format!("{} {}", r.session_id, crate::util::short(&r.meta.title, 40)));
            for k in &rep.skipped_in_use {
                println!("{}", t!("  跳过（正在使用）：{}", "  Skipped (in use): {}", name(k)));
            }
            for (k, why) in &rep.skipped_other {
                println!("{}", t!("  跳过 {}：{why}", "  Skipped {}: {why}", name(k)));
            }
            for d in &rep.not_synced {
                println!("{}", t!("  同步「{d}」失败，那里的副本会在下次同步成功时删除。", "  Couldn't sync with “{d}”, so the copies there are deleted at the next successful sync."));
            }
            // They were asked for by name, so a script has to know.
            if dn < rows.len() {
                return Err(Partly(String::new()).into());
            }
            Ok(())
        }
        Cmd::Restore { id, version, as_new, map, project_dir, force, dry_run, json } => {
            sessions::restore(sessions::RestoreArgs { id, version, as_new, map, project_dir, force, dry_run, json })
        }
        Cmd::Wake { session, project_dir, force, json } => sessions::wake(&session, project_dir, force, json),
        Cmd::Versions { id } => {
            let mut e = Engine::open()?;
            let row = e.resolve_new(&id, &progress)?;
            println!("{}", t!("「{}」的历史版本：", "Versions of “{}”:", crate::util::short(&row.meta.title, 60)));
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
                let turns = if s.turns == 1 { "turn " } else { "turns" };
                println!(
                    "{}",
                    t!(
                        "  {:>2}. {}  {}  {:>4} 轮  {:>9}  {}{}",
                        "  {:>2}. {}  {}  {:>4} {turns}  {:>9}  {}{}",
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
                    e.short_ids()?.of(&row.session_id)
                )
            );
            Ok(())
        }
        Cmd::Export { id, out, tools, no_mask, brief } => {
            let mut e = Engine::open()?;
            let row = e.resolve_new(&id, &progress)?;
            let md = if brief {
                e.brief(&row.key)?.text
            } else {
                let (row, parsed) = e.conversation(&row.key, None)?;
                let md = crate::transcript::to_markdown(&row.meta.title, &parsed.turns, crate::transcript::RenderOpts { tools, clip: 0, hide: !no_mask, first: 0 });
                let md = crate::transcript::with_note(md, parsed.missing(tools));
                crate::transcript::with_note(md, e.continues_text(&row, !no_mask))
            };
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
        Cmd::Sync { json } => sessions::sync(json),
        Cmd::Prune { dry_run } => {
            only_the_user(false).or_else(|e| if dry_run { Ok(()) } else { Err(e) })?;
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
            if rep.mended > 0 {
                println!("{}", t!("{} 个版本的记录损坏或丢失，已重新写好。", "The record of {} version(s) was damaged or missing and has been written again.", rep.mended));
            }
            if rep.problems.is_empty() && deep {
                println!(
                    "{}",
                    t!(
                        "✓ {} 个版本、{} 个数据块全部完好（已逐块解密校验）",
                        "✓ All {} versions and {} chunks are intact (every chunk decrypted and checked)",
                        rep.snapshots,
                        rep.chunks_checked
                    )
                );
            } else if rep.problems.is_empty() {
                println!(
                    "{}",
                    t!(
                        "✓ {} 个版本的记录都能读取，备份文件都在，大小也对。没有检查文件内容；要逐块校验，请运行 hibernut verify --deep",
                        "✓ The records of all {} versions can be read, and every backup file is there with the right size. The content wasn't checked; hibernut verify --deep does that",
                        rep.snapshots
                    )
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
            let (n, unreadable) = e.reindex(&progress)?;
            println!("{}", t!("✓ 已从备份读取 {n} 个版本", "✓ Loaded {n} versions from backup"));
            if unreadable > 0 {
                println!("{}", t!("另有 {unreadable} 个版本读不出来。运行 hibernut verify 查看详情", "{unreadable} more can't be read. Run hibernut verify for details"));
            }
            Ok(())
        }
        Cmd::Key { cmd } => {
            only_the_user(matches!(cmd, KeyCmd::Show | KeyCmd::Saved))?;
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
            only_the_user(false).or_else(|e| if value.is_none() { Ok(()) } else { Err(e) })?;
            let mut e = Engine::open()?;
            match (key, value) {
                (Some(k), Some(v)) => {
                    e.cfg.set_key(&k, &v)?;
                    e.save_config()?;
                    println!("✓ {k} = {v}");
                }
                (name, _) => print_settings(&e, name.as_deref())?,
            }
            Ok(())
        }
        Cmd::Devices { json } => sessions::devices(json),
        Cmd::Daemon => crate::web::run_daemon(),
        Cmd::Service { cmd } => service(cmd),
        Cmd::Web { no_open } => crate::web::run_foreground(!no_open),
        Cmd::Update { check, yes } => update(check, yes),
        Cmd::Mcp { cmd } => match cmd {
            None => crate::mcp::serve(),
            Some(McpCmd::Install { targets, dry_run }) => {
                let t = if targets.is_empty() { vec!["claude".into(), "codex".into()] } else { targets };
                let done = crate::mcp::install(&t, dry_run)?;
                for r in &done {
                    println!("{}", r.text);
                    if let Some(cmd) = &r.command {
                        println!("  {cmd}");
                    }
                }
                if done.iter().any(|r| !r.ok) {
                    return Err(Partly(String::new()).into());
                }
                Ok(())
            }
        },
        #[cfg(feature = "tui")]
        Cmd::Tui => only_the_user(false).and_then(|()| crate::tui::run()),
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
                    println!("{}  {}  {}", r.id, crate::util::fit(&ago(r.created), 14), r.summary);
                }
                return Ok(());
            };
            let r = e.index.request(&id)?.context(s("找不到这个请求", "No such request"))?;
            // Who asked could say yes to itself otherwise.
            only_the_user(true)?;
            if r.status == "pending" && !confirm(&t!("AI 请求：{}。同意？", "An AI asks: {}. Approve?", r.summary))? {
                return Ok(());
            }
            println!("{}", t!("执行：{}", "Running: {}", r.summary));
            let out = crate::mcp::execute_request(&mut e, &r.id)?;
            println!("✓ {out}");
            Ok(())
        }
        Cmd::Deny { id } => {
            let e = Engine::open()?;
            let summary = crate::mcp::deny_request(&e, &id)?;
            println!("{}", t!("已拒绝：{summary}", "Turned down: {summary}"));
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
/// confirm that it's saved. Without a terminal it would end up in a log or with
/// an AI, and nobody would have saved it.
fn confirm_recovery_key(e: &mut Engine) -> Result<bool> {
    if only_the_user(true).is_err() {
        bail!(crate::crypto::KeyError::RecoveryKeyUnconfirmed);
    }
    eprintln!("\n{}\n", recovery_key_intro());
    eprintln!("  {}\n", crate::crypto::pretty_recovery_key(&e.store.keys().recovery_key()));
    eprintln!(
        "{}",
        s(
            "归档会移除原文件。如果这台电脑坏了或丢了，要靠它或备份密码才能打开归档的会话。",
            "Archiving removes the original files. If this computer breaks or gets lost, only this key or the backup passphrase opens the archived sessions."
        )
    );
    if !confirm(s("已经把恢复密钥保存好了？", "Have you saved the recovery key?"))? {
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
    print_unread(&e);
    println!("\n{}", s("下一步：", "Next:"));
    println!("{}", s("  hibernut dest add folder <路径>   添加备份位置（移动硬盘、NAS…）", "  hibernut dest add folder <path>   add a backup location (external drive, NAS…)"));
    println!("{}", s("  hibernut backup                  立刻备份一次", "  hibernut backup                   back up now"));
    println!("{}", s("  hibernut service install         开机自动在后台备份", "  hibernut service install          back up in the background at login"));
    println!("{}", s("  hibernut web                     打开界面", "  hibernut web                      open the web UI"));
    // Running this counts as choosing how old sessions are archived.
    let first = !e.cfg.onboarding_done;
    e.cfg.onboarding_done = true;
    e.save_config()?;
    if let Some(days) = e.cfg.auto_archive_days.filter(|_| first) {
        println!(
            "\n{}",
            t!(
                "后台运行时，超过 {days} 天未修改的会话会自动归档（校验后才移除原文件，随时可恢复）。不想要：hibernut settings auto-archive off",
                "While it runs in the background, sessions not modified for {days} days are archived automatically (verified first, restorable anytime). To turn that off: hibernut settings auto-archive off"
            )
        );
    }
    Ok(())
}

/// Folders whose sessions are shown as they were before.
fn print_unread(e: &Engine) {
    for u in e.unread() {
        println!("  ! {}", u.text());
    }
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
        // With the year if they aren't all of this one.
        let this_year = chrono::Local::now().format("%Y").to_string();
        let time = |ms: i64, f: &str| chrono::DateTime::from_timestamp_millis(ms).map(|t| t.with_timezone(&chrono::Local).format(f).to_string()).unwrap_or_default();
        let (format, wide) = if list.iter().all(|r| time(r.ts, "%Y") == this_year) { ("%m-%d %H:%M:%S", 14) } else { ("%Y-%m-%d %H:%M:%S", 19) };
        let line = |at: &str, model: &str, cells: [&str; 5], title: &str| {
            let cells: String = cells.iter().zip([10, 10, 10, 10, 13]).map(|(c, w)| right(c, w)).collect();
            println!("  {} {} {cells}  {}", crate::util::fit(at, wide), crate::util::fit(model, 26), crate::util::fit(title, 30).trim_end());
        };
        line(s("时间", "Time"), s("模型", "Model"), [s("输入", "Input"), s("输出", "Output"), s("缓存读取", "Cached"), s("耗时", "Took"), s("估算费用", "Est. cost")], s("会话", "Session"));
        for r in &list {
            let model = [r.model.as_str(), r.effort.as_str()].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" ");
            let took = r.ms.map_or("—".to_string(), |ms| format!("{:.1}s", ms as f64 / 1000.0));
            let title = r.title.as_deref().unwrap_or(&r.session);
            line(&time(r.ts, format), &model, [&count(r.sum.input), &count(r.sum.output), &count(r.sum.cache_read), &took, &r.sum.cost_amount(4)], title);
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
    let pct = |x: &Sum| format!("{:.0}%", x.hit_rate() * 100.0);
    let row = |name: &str, x: &Sum| {
        let cells = [count(x.input), count(x.output), count(x.cache_read), pct(x), x.calls.to_string()];
        let note = x.unpriced_note().map(|n| format!(" · {n}")).unwrap_or_default();
        println!("  {} {}{:>13}{note}", crate::util::fit(name, 24), cells.iter().map(|c| format!("{c:>10}")).collect::<String>(), x.cost_amount(2));
    };
    let right = |c: &str, w: usize| format!("{}{c}", " ".repeat(w.saturating_sub(crate::util::width(c))));
    let head = [s("输入", "Input"), s("输出", "Output"), s("缓存读取", "Cached"), s("命中率", "Hit rate"), s("请求", "Requests")];
    println!("  {} {}{}", " ".repeat(24), head.iter().map(|c| right(c, 10)).collect::<String>(), right(s("估算费用", "Est. cost"), 13));
    match by {
        "tool" => r.agents.iter().for_each(|a| row(a.name, &a.sum)),
        "day" => {
            let format = match r.unit {
                // Nothing else here says which day "all" began on.
                "hour" if range == Range::All => "%Y-%m-%d %H:%M",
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
    println!("{}", s("  输入不含缓存读取。费用按公开的 API 标价估算，不是账单。", "  Input leaves out cache reads. Costs are estimated from public API prices and are not a bill."));
    let unknown: Vec<&str> = r.models.iter().filter(|m| m.sum.unpriced_calls > 0 && !m.model.is_empty()).map(|m| m.model.as_str()).collect();
    if !unknown.is_empty() {
        println!("{}", t!("  没有已知的公开标价，不计入费用：{}", "  No known public price, left out of the cost: {}", unknown.join(s("、", ", "))));
    }
    Ok(())
}

fn status(json: bool) -> Result<()> {
    let mut e = Engine::open()?;
    e.scan(&progress)?;
    // The usage below must say what `hibernut usage` and the web page say.
    e.scan_usage(&progress)?;
    let o = e.overview()?;
    let scheduler = crate::scheduler::status(&e.paths, &e.cfg);
    if json {
        let mut v = serde_json::to_value(&o)?;
        v["scheduler"] = serde_json::to_value(&scheduler)?;
        println!("{}", serde_json::to_string_pretty(&v)?);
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
    if let Ok(ms) = e.semantic_status() {
        let mode = ms.mode.label();
        let sess_noun = en_sessions_u64(ms.total_sessions);
        let chunk_noun = if ms.total_chunks == 1 { "passage" } else { "passages" };
        let sess_summary = if ms.model_ready && ms.embedded_sessions < ms.indexed_sessions {
            t!(
                "{}/{} 个会话已建立语义索引（全文搜索已就绪 {} 个）",
                "{}/{} semantically indexed ({} full-text ready)",
                ms.embedded_sessions,
                ms.total_sessions,
                ms.indexed_sessions
            )
        } else {
            t!(
                "{}/{} 个会话可搜索",
                "{}/{} searchable {sess_noun}",
                ms.indexed_sessions,
                ms.total_sessions
            )
        };
        println!(
            "{}",
            t!(
                "  搜索：{sess_summary} · {} 段内容（{mode}）",
                "  Search: {sess_summary} · {} {chunk_noun} ({mode})",
                ms.total_chunks
            )
        );
    }
    let req_noun = if o.month_usage.sum.calls == 1 { "request" } else { "requests" };
    println!(
        "{}",
        t!(
            "  近 30 天用量：{} tokens · {} 次请求 · {}",
            "  Last 30 days usage: {} tokens · {} {req_noun} · {}",
            crate::usage::human_count(o.month_usage.tokens),
            o.month_usage.sum.calls,
            o.month_usage.sum.cost_text()
        )
    );
    let policy = if o.auto_put_away_enabled && o.onboarding_needed {
        t!("自动归档：等你选择（建议 {} 天未修改）", "Auto-archive: waiting for your choice (suggested: not modified for {}d)", o.auto_put_away_days)
    } else if o.auto_put_away_enabled {
        t!("自动归档已开启 · {} 天未修改", "Auto-archive on · not modified for {}d", o.auto_put_away_days)
    } else {
        s("自动归档：已关闭", "Auto-archive: off").to_string()
    };
    let backup = if o.destinations.is_empty() {
        s("本地存储（未设外部备份盘）", "local store (no backup drive)").to_string()
    } else {
        let names = o.destinations.iter().map(|d| d.name.as_str()).collect::<Vec<_>>().join(s("、", ", "));
        // A computer that has nothing of its own syncs without backing up.
        let read = o.destinations.iter().map(|d| d.last_sync).max().filter(|_| o.here == 0);
        let last = if o.last_backup > 0 { o.last_backup } else { read.unwrap_or(0) };
        let when = if last > 0 { ago(last) } else { s("还没有备份过", "nothing backed up yet").into() };
        t!("备份盘：{names}（{when}）", "backup: {names} ({when})")
    };
    println!("  {policy} · {backup}");
    println!("  {}", crate::scheduler::status_line(&scheduler));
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
    print_unread(&e);
    if let Some(c) = o.claude_cleanup.filter(|c| c.gap) {
        let (days, file) = (c.days, crate::util::tilde(&c.settings));
        let sooner = c.archive_days.map(|d| t!("提早自动归档（hibernut settings auto-archive {d}）、", "archive sooner (hibernut settings auto-archive {d}), ")).unwrap_or_default();
        let way_out = match c.held_by {
            Some("paused") => t!("hibernut 已暂停，运行 hibernut settings paused off 继续", "hibernut is paused: run hibernut settings paused off to resume"),
            Some(_) => t!(
                "自动归档要等你保存恢复密钥后才会开始：运行 hibernut key export <文件>",
                "Auto-archive starts once you have saved your recovery key: run hibernut key export <file>"
            ),
            None => t!("可以{sooner}添加备份位置，或在 {file} 里调大 cleanupPeriodDays", "You can {sooner}add a backup location, or raise cleanupPeriodDays in {file}"),
        };
        println!(
            "{}",
            t!(
                "\n  ! Claude Code 会自己删除超过 {days} 天未修改的会话，而那时 hibernut 可能还没有副本。{way_out}",
                "\n  ! Claude Code itself deletes sessions not modified for {days} days, maybe before hibernut has a copy. {way_out}"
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
            t!("\n  ! 有 {} 个 AI 请求等用户本人确认：在 hibernut 窗口里，或在自己的终端里运行 hibernut approve", "\n  ! {} AI requests are waiting for the user: in the hibernut window, or with hibernut approve in their own terminal", o.pending_requests)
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
                    "\n  有 {n} 个超过 {days} 天未修改的旧会话可归档（预计释放 {est}）：hibernut archive（随时用 hibernut restore <id> 恢复）",
                    "\n  {n} {noun} not modified for {days} days ready to archive (~{est} freed): hibernut archive (restore anytime with hibernut restore <id>)"
                )
            );
        } else {
            println!(
                "{}",
                t!(
                    "\n  有 {n} 个超过 {days} 天未修改的旧会话可归档：hibernut archive（随时用 hibernut restore <id> 恢复）",
                    "\n  {n} {noun} not modified for {days} days ready to archive: hibernut archive (restore anytime with hibernut restore <id>)"
                )
            );
        }
    }
    Ok(())
}

/// All settings, or only the one named.
fn print_settings(e: &Engine, only: Option<&str>) -> Result<()> {
    let c = &e.cfg;
    let mut lines: Vec<String> = vec![];
    let onoff = |b: bool| if b { s("开", "on") } else { s("关", "off") };
    lines.push(format!("device-name      {}", c.device_name));
    lines.push(t!("auto-backup      {}（每 {} 分钟）", "auto-backup      {} (every {} min)", onoff(c.auto_backup), c.backup_interval_min));
    lines.push(format!("old-after        {}d", c.old_after_days));
    lines.push(format!(
        "auto-archive     {}",
        c.auto_archive_days.map(|d| t!("超过 {d} 天未修改自动归档", "archive after {d} days without changes")).unwrap_or(s("关（手动）", "off (manual)").into())
    ));
    lines.push(format!("put-away-mode    {}", c.put_away_mode.as_str()));
    lines.push(format!("compression      {}", c.compression_level));
    lines.push(t!(
        "retention        每天 {} / 每周 {} / 每月 {}",
        "retention        daily {} / weekly {} / monthly {}",
        c.retention.daily,
        c.retention.weekly,
        c.retention.monthly
    ));
    lines.push(format!("agent.claude     {}", onoff(c.agents.claude)));
    lines.push(format!("agent.codex      {}", onoff(c.agents.codex)));
    lines.push(format!("agent.agy        {}", onoff(c.agents.agy)));
    for (name, label) in [("claude-dir", "claude"), ("codex-dir", "codex")] {
        lines.push(format!("{name:<16} {}", e.root(label).map(|r| r.path.display().to_string()).unwrap_or_default()));
    }
    lines.push(format!("ai               {}", onoff(c.ai.enabled)));
    lines.push(format!("ai-mask          {}", onoff(c.ai.mask_secrets)));
    lines.push(format!("web-port         {}", c.web.port));
    lines.push(format!("paused           {}", onoff(c.paused)));
    lines.push(format!("language         {}", c.language));
    lines.push(format!("check-updates    {}", onoff(c.check_updates)));
    if let Some(name) = only {
        let name = name.trim().replace('_', "-");
        let name = if name == "backup-interval" { "auto-backup".into() } else { name }; // said on that line
        let line = lines.iter().find(|l| l.split_whitespace().next() == Some(name.as_str()));
        println!("{}", line.with_context(|| t!("没有这个设置：{name}。运行 `hibernut settings` 列出全部", "No such setting: {name}. Run `hibernut settings` to list them"))?);
        return Ok(());
    }
    println!("{}", lines.join("\n"));
    println!(
        "{}",
        s(
            "\n修改设置：hibernut settings <名称> <值>，例如 hibernut settings auto-archive 14d",
            "\nChange a setting: hibernut settings <name> <value>, e.g. hibernut settings auto-archive 14d"
        )
    );
    Ok(())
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
            if e.index.kv_get("last_backup")?.is_none() {
                println!("{}", s("  运行 `hibernut backup` 把这台电脑上的会话备份到那里。", "  Run `hibernut backup` to back up this computer's sessions there."));
            }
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

/// Which messages, numbered as `hibernut show` does.
fn fmt_messages(first: u32, last: u32) -> String {
    if first == last { format!("#{}", first + 1) } else { format!("#{}-{}", first + 1, last + 1) }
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
        bail!("{}", s("请输入要搜索的问题或关键词", "Enter a question or keywords to search for"));
    }
    let agent = agent.map(parse_agent).transpose()?;
    let since_ms = parse_since_ms(since)?;
    let mut e = Engine::open()?;
    // What is new since is part of the library too: without it, coverage would
    // claim to be complete.
    e.scan(&crate::engine::no_progress)?;
    if !crate::recall::paused(&e)? {
        crate::recall::catch_up(&e, crate::recall::CATCH_UP, || true)?;
    }
    let rq = crate::recall::RecallQuery {
        query: q.to_string(),
        agent,
        project: project.map(str::trim).filter(|s| !s.is_empty()).map(str::to_string),
        since_ms,
        limit: limit.clamp(1, 50),
        neighbors: neighbors.min(3),
        ..Default::default()
    };
    let res = e.recall(&rq)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&res)?);
        return Ok(());
    }
    let mode_desc = match res.mode {
        crate::recall::RecallMode::Hybrid => s("语义 + 全文", "Semantic + Full-text"),
        crate::recall::RecallMode::Bm25 if res.model_ready => s("全文搜索（语义索引还没建好）", "Full-text (semantic index not built yet)"),
        crate::recall::RecallMode::Bm25 => s(
            "全文搜索（运行 `hibernut semantic enable` 启用本地双语语义搜索）",
            "Full-text (run `hibernut semantic enable` for local bilingual semantic search)",
        ),
    };
    let covered = || {
        let c = &res.coverage;
        if !c.complete {
            let noun = en_sessions_u64(c.discovered_sessions);
            println!(
                "{}",
                t!(
                    "  提示：目前只索引了 {}/{} 个会话，结果可能不全。运行 `hibernut semantic backfill` 可索引其余会话。",
                    "  Tip: only {}/{} {noun} indexed so far, so this may be incomplete — run `hibernut semantic backfill` to index the rest.",
                    c.fts_indexed_sessions,
                    c.discovered_sessions
                )
            );
        }
    };
    if res.hits.is_empty() {
        println!("{}", t!("没有找到相关内容（{mode_desc}）。", "No matches ({mode_desc})."));
        covered();
        return Ok(());
    }
    let hit_noun = if res.hits.len() == 1 { "match" } else { "matches" };
    println!(
        "{}",
        t!(
            "找到 {} 处相关内容（{} · {} ms）",
            "Found {} {hit_noun} ({} · {} ms)",
            res.hits.len(),
            mode_desc,
            res.elapsed_ms
        )
    );
    covered();
    let ids = e.short_ids()?;
    for (i, h) in res.hits.iter().enumerate() {
        let when = chrono::DateTime::from_timestamp_millis(h.ts)
            .map(|dt| dt.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string())
            .unwrap_or_else(|| ago(h.ts));
        let proj = if h.project.is_empty() {
            s("无项目", "no project").to_string()
        } else {
            crate::util::tilde(std::path::Path::new(&h.project))
        };
        let state_note = match h.state {
            State::Local => String::new(),
            State::Remote => format!(" · {}", t!("已归档（{}）", "Archived ({})", e.device_label(&h.device))),
            _ => format!(" · {}", s("已归档", "Archived")),
        };
        println!(
            "\n[{}] {} {} · {} · {} · {} · {} · {:.2}{}",
            i + 1,
            agent_mark(h.agent),
            h.agent.name(),
            proj,
            when,
            ids.of(&h.session_id),
            fmt_messages(h.message_start, h.message_end),
            h.score,
            state_note
        );
        if !h.title.is_empty() {
            println!("    {}", crate::util::short(&h.title, 76));
        }
        for nb in &h.before {
            println!("    ┌ [{} · {}]", s("上文", "before"), fmt_messages(nb.message_start, nb.message_end));
            print_indented("    │ ", &nb.text);
        }
        print_indented("    ┃ ", &h.text);
        for nb in &h.after {
            println!("    └ [{} · {}]", s("下文", "after"), fmt_messages(nb.message_start, nb.message_end));
            print_indented("    │ ", &nb.text);
        }
    }
    println!(
        "{}",
        t!(
            "\n查看完整会话：hibernut show {}",
            "\nRead full session: hibernut show {}",
            ids.of(&res.hits[0].session_id)
        )
    );
    Ok(())
}

fn semantic_progress_fn(quiet: bool) -> impl Fn(&str, usize, usize, &str) + Sync {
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
            "embed" => s("建立语义索引", "Embedding passages"),
            "index" | "backfill" => s("建立全文索引", "Indexing sessions"),
            "rebuild" => s("重建搜索索引", "Rebuilding the search index"),
            "scan" => s("扫描会话", "Scanning"),
            _ => s("建立搜索索引", "Indexing sessions"),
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

fn print_backfill_report(rep: &crate::recall::BackfillReport, rebuilt: bool) {
    let snoun = en_sessions(rep.indexed_sessions);
    let cnoun = if rep.chunks_written == 1 { "passage" } else { "passages" };
    if rebuilt {
        println!(
            "{}",
            t!(
                "✓ 已重建搜索索引：{} 个会话，{} 段内容（{}），剩余 {} 个待索引",
                "✓ Rebuilt the search index: {} {snoun}, {} {cnoun} ({}), {} remaining",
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
                "✓ 搜索索引已更新：新增/更新 {} 个会话，{} 段内容（{}），剩余 {} 个待索引",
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

fn semantic_status_cmd(json: bool) -> Result<()> {
    let e = Engine::open()?;
    let st = e.semantic_status()?;
    if json {
        println!("{}", serde_json::to_string_pretty(&st)?);
        return Ok(());
    }
    println!("{}", t!("hibernut 语义搜索 · {}", "hibernut semantic search · {}", st.mode.label()));
    println!();
    let model_state = if st.test_embedder {
        s("测试向量器已启用", "test embedder active").to_string()
    } else if st.model_downloaded {
        t!("已就绪（{}，{}）", "ready ({}, {})", st.model_name, human_bytes(st.model_bytes))
    } else {
        t!("未下载（{}，运行 `hibernut semantic enable` 下载到本地）", "not downloaded ({} — run `hibernut semantic enable`)", st.model_name)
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
                st.unembedded_sessions
            )
        );
    }
    if st.pending_sessions > 0 {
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
            "  已索引内容：{} 段（{} 段有向量）· 索引文件 {}",
            "  Passages:        {} ({} embedded) · index file {}",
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
                "  提示：当前已支持关键词与代码标识符搜索；运行 `hibernut semantic enable` 可启用中英双语语义搜索（模型本地运行，会话不外发）。",
                "  Tip: Keyword & code search works now. Run `hibernut semantic enable` for local bilingual semantic search (runs 100% locally)."
            )
        );
    } else if st.pending_sessions + st.unembedded_sessions > 0 {
        println!(
            "\n{}",
            s(
                "  提示：运行 `hibernut semantic backfill` 可继续索引剩余旧会话。",
                "  Tip: Run `hibernut semantic backfill` to index remaining sessions."
            )
        );
    }
    Ok(())
}

fn semantic_cmd(cmd: Option<SemanticCmd>, top_json: bool) -> Result<()> {
    match cmd {
        None => semantic_status_cmd(top_json),
        Some(SemanticCmd::Status { json }) => semantic_status_cmd(json || top_json),
        Some(SemanticCmd::Download { json }) => {
            let json = json || top_json;
            let mut e = Engine::open()?;
            let prog = semantic_progress_fn(json);
            let dl = e.semantic_download_model(&prog)?;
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
        Some(SemanticCmd::Enable { limit, json }) => {
            let json = json || top_json;
            let mut e = Engine::open()?;
            let prog = semantic_progress_fn(json);
            let dl = e.semantic_download_model(&prog)?;
            let bf = match limit {
                Some(0) => None,
                other => {
                    e.scan(&prog)?;
                    Some(e.semantic_backfill(other, &prog)?)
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
        Some(SemanticCmd::Backfill { limit, json }) => {
            let json = json || top_json;
            let mut e = Engine::open()?;
            let prog = semantic_progress_fn(json);
            e.scan(&prog)?;
            let rep = e.semantic_backfill(limit, &prog)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&rep)?);
                return Ok(());
            }
            print_backfill_report(&rep, false);
            Ok(())
        }
        Some(SemanticCmd::Rebuild { json }) => {
            let json = json || top_json;
            let mut e = Engine::open()?;
            let prog = semantic_progress_fn(json);
            e.scan(&prog)?;
            let rep = e.semantic_rebuild(&prog)?;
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
    fn cli_help_and_semantic_subcommands_build_cleanly() {
        crate::i18n::set("zh");
        let mut zh = cli_command();
        let zh_help = zh.render_help().to_string();
        zh.clone().debug_assert();
        fn untranslated(c: &Command) -> Vec<String> {
            let han = |t: String| t.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c));
            let own = c.get_about().is_none_or(|a| !han(a.to_string())).then(|| c.get_name().to_string());
            own.into_iter().chain(c.get_subcommands().filter(|c| c.get_name() != "help").flat_map(untranslated)).collect()
        }
        assert_eq!(untranslated(&zh), Vec::<String>::new());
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

        assert!(Cli::try_parse_from(["hibernut", "semantic"]).is_ok());
        assert!(Cli::try_parse_from(["hibernut", "semantic", "status", "--json"]).is_ok());
        assert!(Cli::try_parse_from(["hibernut", "semantic", "enable", "--limit", "10"]).is_ok());
        assert!(Cli::try_parse_from(["hibernut", "semantic", "download"]).is_ok());
        assert!(Cli::try_parse_from(["hibernut", "semantic", "backfill", "--limit", "25"]).is_ok());
        assert!(Cli::try_parse_from(["hibernut", "semantic", "rebuild"]).is_ok());
        assert!(Cli::try_parse_from(["hibernut", "memory"]).is_err());
        assert!(Cli::try_parse_from(["hibernut", "wake", "2c81d0e4", "--project-dir", "/tmp/proj", "--json"]).is_ok());
        assert!(Cli::try_parse_from(["hibernut", "restore", "2c81d0e4", "--dry-run"]).is_ok());
        assert!(Cli::try_parse_from(["hibernut", "archive", "--dry-run"]).is_ok());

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
