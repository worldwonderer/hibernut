//! Finding sessions on disk.
//!
//! Each agent keeps sessions in its own layout. A *root* is one folder we scan
//! (e.g. `~/.claude/projects`); a session is a set of files under that root,
//! always stored with paths relative to it. Relative paths are what make
//! restoring onto another computer work: the same root label resolves to that
//! computer's own folder.

pub mod agy;
pub mod claude;
pub mod codex;
pub mod names;

use crate::config::Config;
use anyhow::Result;
use names::Names;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentKind {
    Claude,
    Codex,
    Agy,
}

impl AgentKind {
    pub fn name(self) -> &'static str {
        match self {
            AgentKind::Claude => "Claude Code",
            AgentKind::Codex => "Codex",
            AgentKind::Agy => "Antigravity",
        }
    }
    pub fn slug(self) -> &'static str {
        match self {
            AgentKind::Claude => "claude",
            AgentKind::Codex => "codex",
            AgentKind::Agy => "agy",
        }
    }
    pub fn parse(s: &str) -> Option<AgentKind> {
        match s.to_ascii_lowercase().as_str() {
            "claude" | "claude-code" | "claudecode" | "cc" => Some(AgentKind::Claude),
            "codex" => Some(AgentKind::Codex),
            "agy" | "antigravity" | "gemini" => Some(AgentKind::Agy),
            _ => None,
        }
    }
    pub fn all() -> [AgentKind; 3] {
        [AgentKind::Claude, AgentKind::Codex, AgentKind::Agy]
    }
}

/// One folder that holds sessions of one agent.
#[derive(Debug, Clone)]
pub struct Root {
    /// Stable label stored in backups: "claude", "codex", "agy-cli", "agy-ide".
    pub label: String,
    pub agent: AgentKind,
    pub path: PathBuf,
}

/// Map a stored root label to the agent it belongs to.
pub fn agent_of_label(label: &str) -> Option<AgentKind> {
    match label {
        "claude" => Some(AgentKind::Claude),
        "codex" => Some(AgentKind::Codex),
        l if l.starts_with("agy") => Some(AgentKind::Agy),
        _ => None,
    }
}

/// All roots enabled in settings, with env overrides
/// (`HIBERNUT_CLAUDE_DIR`, `HIBERNUT_CODEX_DIR`, `HIBERNUT_AGY_CLI_DIR`, `HIBERNUT_AGY_IDE_DIR`).
/// A folder that isn't in settings yet is where the tool's own variable says
/// (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`), or the usual place; see `remember_folders`.
pub fn roots(cfg: &Config) -> Vec<Root> {
    let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
    let pick = |env: &str, set: &Option<PathBuf>, default: PathBuf| -> PathBuf {
        std::env::var_os(env)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| set.clone())
            .unwrap_or(default)
    };
    let own = |env: &str, usual: &str| std::env::var_os(env).filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| home.join(usual));
    let mut out = vec![];
    if cfg.agents.claude {
        out.push(Root {
            label: "claude".into(),
            agent: AgentKind::Claude,
            // Always the inner folder: backups have the paths from there.
            path: claude::projects_dir(&pick("HIBERNUT_CLAUDE_DIR", &cfg.agents.claude_dir, own("CLAUDE_CONFIG_DIR", ".claude").join("projects"))),
        });
    }
    if cfg.agents.codex {
        out.push(Root {
            label: "codex".into(),
            agent: AgentKind::Codex,
            path: pick("HIBERNUT_CODEX_DIR", &cfg.agents.codex_dir, own("CODEX_HOME", ".codex")),
        });
    }
    if cfg.agents.agy {
        out.push(Root {
            label: "agy-cli".into(),
            agent: AgentKind::Agy,
            path: pick("HIBERNUT_AGY_CLI_DIR", &cfg.agents.agy_cli_dir, home.join(".gemini/antigravity-cli")),
        });
        out.push(Root {
            label: "agy-ide".into(),
            agent: AgentKind::Agy,
            path: pick("HIBERNUT_AGY_IDE_DIR", &cfg.agents.agy_ide_dir, home.join(".gemini/antigravity")),
        });
    }
    out
}

/// Keep the folders of tools that can be elsewhere in the settings, once they
/// are there: a terminal may have a variable that the background service
/// doesn't, and both must look at the same one. Says whether one was added.
pub fn remember_folders(cfg: &mut Config) -> bool {
    let mut added = false;
    for r in roots(cfg) {
        let (env, set) = match r.label.as_str() {
            "claude" => ("HIBERNUT_CLAUDE_DIR", &mut cfg.agents.claude_dir),
            "codex" => ("HIBERNUT_CODEX_DIR", &mut cfg.agents.codex_dir),
            _ => continue,
        };
        if set.is_none() && std::env::var_os(env).is_none_or(|v| v.is_empty()) && r.path.exists() {
            *set = Some(std::path::absolute(&r.path).unwrap_or(r.path));
            added = true;
        }
    }
    added
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct FileStat {
    /// Path relative to the root, with `/` separators.
    pub rel: String,
    pub size: u64,
    pub mtime: i64,
    /// Where a link points. It's kept as a link, and not followed. The time of
    /// one says nothing, so it's 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
}

/// A session found on disk.
#[derive(Debug, Clone)]
pub struct Found {
    pub agent: AgentKind,
    pub root: String,
    pub id: String,
    pub files: Vec<FileStat>,
}

impl Found {
    pub fn size(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }
    pub fn mtime(&self) -> i64 {
        self.files.iter().map(|f| f.mtime).max().unwrap_or(0)
    }
    /// Changes whenever any file is added, removed, resized or touched.
    pub fn fingerprint(&self) -> String {
        let mut h = blake3::Hasher::new();
        let mut files: Vec<&FileStat> = self.files.iter().collect();
        files.sort_by(|a, b| a.rel.cmp(&b.rel));
        for f in files {
            h.update(f.rel.as_bytes());
            h.update(&f.size.to_le_bytes());
            h.update(&f.mtime.to_le_bytes());
            h.update(f.link.as_deref().unwrap_or_default().as_bytes());
        }
        h.finalize().to_hex()[..32].to_string()
    }
    /// The names of its files, without links.
    pub fn rels(&self) -> Vec<String> {
        self.files.iter().filter(|f| f.link.is_none()).map(|f| f.rel.clone()).collect()
    }
}

/// What we know about a session (shown in lists, searched, kept in backups).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Meta {
    pub title: String,
    /// Working directory of the session (project).
    pub project: String,
    pub model: String,
    /// Opaque account id from the session (never an email).
    pub account: String,
    /// "login", "api_key", or a provider name (e.g. "deepseek").
    pub provider: String,
    /// Where it ran: "claude-desktop", "cli", "Codex Desktop"…
    pub origin: String,
    pub turns: u32,
    pub first_user: String,
    pub last_reply: String,
    pub started: i64,
    /// The tool has no title for it: this one is made from what was said. Only
    /// known right after parsing; never stored.
    #[serde(skip)]
    pub title_derived: bool,
}

impl Meta {
    /// Short project name for display ("payments-api").
    pub fn project_name(&self) -> String {
        let p = self.project.trim_end_matches('/');
        p.rsplit('/').next().unwrap_or(p).to_string()
    }
}

pub fn discover(root: &Root) -> Result<Vec<Found>> {
    if !root.path.is_dir() {
        return Ok(vec![]);
    }
    match root.agent {
        AgentKind::Claude => claude::discover(root),
        AgentKind::Codex => codex::discover(root),
        AgentKind::Agy => agy::discover(root),
    }
}

/// What is in a root right now, and which folders in it can't be read. What
/// was known about those must not be taken for gone.
#[derive(Debug, Default)]
pub struct Listing {
    pub found: Vec<Found>,
    pub unread: Vec<(PathBuf, std::io::Error)>,
}

/// `discover` for the scan. A folder that isn't there is no problem: then the
/// tool isn't installed, or doesn't use it.
pub fn look(root: &Root) -> Listing {
    look_with(root, &Names::default())
}

/// `look`, with what is remembered of the folders.
pub fn look_with(root: &Root, names: &Names) -> Listing {
    let mut unread = vec![];
    let subs: &[&str] = match root.agent {
        AgentKind::Claude => &["projects"],
        AgentKind::Codex => &["sessions", "archived_sessions"],
        AgentKind::Agy => &["conversations", "brain"],
    };
    // Codex and Claude also list what is below these.
    for dir in std::iter::once(root.path.clone()).chain(subs.iter().map(|s| root.path.join(s))) {
        list(&dir, &mut unread);
    }
    let found = match root.agent {
        _ if !root.path.is_dir() => Ok(vec![]),
        AgentKind::Claude => claude::discover_all(root, names, &mut unread),
        AgentKind::Codex => codex::discover_all(root, &mut unread),
        AgentKind::Agy => agy::discover_all(root, names),
    };
    let found = found.unwrap_or_else(|e| {
        let e = e.downcast::<std::io::Error>().unwrap_or_else(|e| std::io::Error::other(format!("{e:#}")));
        unread.push((root.path.clone(), e));
        vec![]
    });
    Listing { found, unread }
}

/// For a path that can't be looked at: note if that is for want of permission.
pub(crate) fn denied(path: &Path, unread: &mut Vec<(PathBuf, std::io::Error)>) {
    if let Err(e) = std::fs::metadata(path) {
        if e.kind() == std::io::ErrorKind::PermissionDenied {
            unread.push((path.parent().unwrap_or(path).to_path_buf(), e));
        }
    }
}

/// What is in a folder. One that is there but can't be read goes into `unread`.
pub(crate) fn list(dir: &Path, unread: &mut Vec<(PathBuf, std::io::Error)>) -> Vec<PathBuf> {
    use std::io::ErrorKind::{NotADirectory, NotFound};
    match std::fs::read_dir(dir).and_then(|d| d.map(|e| Ok(e?.path())).collect()) {
        Ok(paths) => paths,
        Err(e) => {
            if !matches!(e.kind(), NotFound | NotADirectory) {
                unread.push((dir.to_path_buf(), e));
            }
            vec![]
        }
    }
}

/// One session on disk right now, looking only where it can be when the
/// layout allows (Codex threads can live anywhere, so it searches).
pub fn discover_one(root: &Root, id: &str) -> Option<Found> {
    if !root.path.is_dir() {
        return None;
    }
    match root.agent {
        AgentKind::Claude => claude::discover_one(root, id),
        AgentKind::Agy => agy::discover_one(root, id),
        AgentKind::Codex => codex::discover(root).ok()?.into_iter().find(|f| f.id == id),
    }
}

/// Shared lookups for describing many sessions in one pass (e.g. a scan):
/// loaded at most once per root, on first use, and safe to share across threads.
#[derive(Default)]
pub struct DescribeCtx {
    agy: std::sync::Mutex<std::collections::HashMap<String, std::sync::Arc<std::collections::HashMap<String, agy::Summary>>>>,
    codex: std::sync::Mutex<std::collections::HashMap<String, std::sync::Arc<std::collections::HashMap<String, String>>>>,
}

impl DescribeCtx {
    fn codex_names(&self, root: &Root) -> std::sync::Arc<std::collections::HashMap<String, String>> {
        let mut m = self.codex.lock().unwrap();
        m.entry(root.label.clone()).or_insert_with(|| std::sync::Arc::new(codex::thread_names(&root.path))).clone()
    }
    fn agy_summaries(&self, root: &Root) -> std::sync::Arc<std::collections::HashMap<String, agy::Summary>> {
        let mut m = self.agy.lock().unwrap();
        m.entry(root.label.clone()).or_insert_with(|| std::sync::Arc::new(agy::summaries(&root.path))).clone()
    }
}

/// Whether the tool keeps a title for this session outside of its own files
/// (which would show a change by themselves).
pub fn has_tool_title(root: &Root, id: &str, ctx: &DescribeCtx) -> bool {
    match root.agent {
        AgentKind::Claude => false,
        AgentKind::Codex => ctx.codex_names(root).contains_key(id),
        AgentKind::Agy => ctx.agy_summaries(root).get(id).is_some_and(|s| !s.title.is_empty()),
    }
}

/// Whether the tool says anything about this session outside of its own files.
/// If not, that may only mean that it couldn't be read just now.
pub fn is_known_elsewhere(root: &Root, id: &str, ctx: &DescribeCtx) -> bool {
    match root.agent {
        AgentKind::Claude => false,
        AgentKind::Codex => ctx.codex_names(root).contains_key(id),
        AgentKind::Agy => ctx.agy_summaries(root).contains_key(id),
    }
}

/// Changes whenever `describe` may come to something else: goes by the files it
/// reads, not by everything the session has, and by what the tool says elsewhere.
pub fn text_fingerprint(root: &Root, found: &Found, ctx: &DescribeCtx) -> String {
    let own = format!("{}/", found.id);
    let read = |f: &&FileStat| match root.agent {
        // What its helpers write is in its folder.
        AgentKind::Claude => !f.rel.contains(&own) || f.rel.ends_with("/custom-title.json"),
        AgentKind::Codex => true,
        AgentKind::Agy => f.rel.ends_with("transcript_full.jsonl") || f.rel.ends_with("transcript.jsonl"),
    };
    let files = Found { files: found.files.iter().filter(read).cloned().collect(), ..found.clone() }.fingerprint();
    let said = match root.agent {
        AgentKind::Claude => String::new(),
        AgentKind::Codex => ctx.codex_names(root).get(&found.id).cloned().unwrap_or_default(),
        AgentKind::Agy => ctx.agy_summaries(root).get(&found.id).map(|s| format!("{s:?}")).unwrap_or_default(),
    };
    blake3::hash(format!("{files} {said}").as_bytes()).to_hex()[..32].to_string()
}

/// Read a session's files from disk and work out its metadata and text.
pub fn describe(root: &Root, found: &Found) -> (Meta, String) {
    describe_with(root, found, &DescribeCtx::default())
}

/// `describe`, reusing lookups from `ctx` across calls.
pub fn describe_with(root: &Root, found: &Found, ctx: &DescribeCtx) -> (Meta, String) {
    let parsed = match root.agent {
        AgentKind::Claude => claude::describe(root, found),
        AgentKind::Codex => codex::describe(root, found, &ctx.codex_names(root)),
        AgentKind::Agy => agy::describe(root, found, &ctx.agy_summaries(root)),
    };
    let fallback = || crate::t!("{} 会话 {}", "{} session {}", root.agent.name(), short_id(&found.id));
    match parsed {
        Ok((mut m, t)) => {
            if m.title.trim().is_empty() {
                m.title_derived = true;
                m.title = if m.last_reply.is_empty() { fallback() } else { crate::util::one_line(&m.last_reply, crate::transcript::TITLE) };
            }
            (m, t)
        }
        Err(_) => (Meta { title: fallback(), title_derived: true, ..Default::default() }, String::new()),
    }
}

/// The file that holds the conversation itself (for transcripts).
pub fn primary_file(agent: AgentKind, id: &str, files: &[String]) -> Option<String> {
    match agent {
        AgentKind::Claude => files.iter().find(|f| f.ends_with(&format!("{id}.jsonl"))).cloned(),
        AgentKind::Codex => codex::own_files(id, files).last().map(|f| f.to_string()),
        AgentKind::Agy => {
            // Not that of a thread it started.
            let own = |end: &str| files.iter().find(|f| f.starts_with(&format!("brain/{id}/")) && f.ends_with(end));
            own("transcript_full.jsonl").or_else(|| own("transcript.jsonl")).cloned()
        }
    }
}

/// What a command to copy is written for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shell {
    Posix,
    /// Also the 5.1 that comes with Windows, which has no `&&`.
    PowerShell,
}

impl Shell {
    pub const HERE: Shell = if cfg!(windows) { Shell::PowerShell } else { Shell::Posix };

    fn quote(self, s: &str) -> String {
        match self {
            Shell::Posix => shell_quote(s),
            Shell::PowerShell if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') => s.to_string(),
            Shell::PowerShell => {
                // It takes curly quotes for straight ones.
                let doubled = |c: char| std::iter::repeat_n(c, if matches!(c, '\'' | '‘' | '’' | '‚' | '‛') { 2 } else { 1 });
                format!("'{}'", s.chars().flat_map(doubled).collect::<String>())
            }
        }
    }

    /// Run `cmd` in the folder `dir` (if not empty), with a variable set only for it.
    fn command(self, dir: &str, var: Option<(&str, &str)>, cmd: &str) -> String {
        let dir = (!dir.is_empty()).then(|| self.quote(dir));
        match self {
            Shell::Posix => {
                let cd = dir.map(|d| format!("cd {d} && ")).unwrap_or_default();
                let set = var.map(|(k, v)| format!("{k}={} ", self.quote(v))).unwrap_or_default();
                format!("{cd}{set}{cmd}")
            }
            Shell::PowerShell => {
                // Setting it to nothing, as it mostly was, removes it.
                let run = match var {
                    Some((k, v)) => format!("& {{ $was = $env:{k}; $env:{k} = {}; try {{ {cmd} }} finally {{ $env:{k} = $was }} }}", self.quote(v)),
                    None => cmd.to_string(),
                };
                match dir {
                    Some(d) => format!("Set-Location -LiteralPath {d} -ErrorAction Stop; if ($?) {{ {run} }}"),
                    None => run,
                }
            }
        }
    }
}

/// Command to continue a session in its own tool, if it has one. For a folder
/// other than the tool's usual one it says which, or the tool wouldn't find it.
pub fn resume_command(shell: Shell, root: &Root, id: &str, project: &str) -> Option<String> {
    let home = dirs::home_dir().unwrap_or_default();
    let usual = |dir: &Path| root.path == dir || same_file::is_same_file(&root.path, dir).unwrap_or(false);
    let id = shell.quote(id);
    match root.agent {
        AgentKind::Claude => {
            let own = if usual(&home.join(".claude/projects")) || usual(&home.join(".claude")) { None } else { claude::config_dir(&root.path) };
            let own = own.map(|d| d.to_string_lossy());
            Some(shell.command(project, own.as_deref().map(|d| ("CLAUDE_CONFIG_DIR", d)), &format!("claude --resume {id}")))
        }
        AgentKind::Codex => {
            let own = (!usual(&home.join(".codex"))).then(|| root.path.to_string_lossy());
            Some(shell.command("", own.as_deref().map(|d| ("CODEX_HOME", d)), &format!("codex resume {id}")))
        }
        // The app has no command for it.
        AgentKind::Agy if root.label == "agy-cli" => Some(shell.command(project, None, &format!("agy --resume {id}"))),
        AgentKind::Agy => None,
    }
}

/// What to say before that command.
pub fn resume_label() -> &'static str {
    match Shell::HERE {
        Shell::Posix => crate::i18n::s("继续对话", "Resume with"),
        Shell::PowerShell => crate::i18n::s("继续对话（粘贴到 PowerShell）", "Resume with (paste into PowerShell)"),
    }
}

pub fn short_id(id: &str) -> &str {
    &id[..id.len().min(8)]
}

pub fn shell_quote(s: &str) -> String {
    if s.chars().all(|c| c.is_ascii_alphanumeric() || "/._-~".contains(c)) {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

/// Stat a file into a FileStat relative to `root` (following symlinks if the target is a regular file).
pub(crate) fn stat(root: &Path, path: &Path) -> Option<FileStat> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let rel = path.strip_prefix(root).ok()?.to_string_lossy().replace('\\', "/");
    Some(FileStat { rel, size: meta.len(), mtime: crate::util::mtime_ms(&meta), link: None })
}

/// All files and links in a session's folder `dir` (recursively), relative to
/// `root`. Links to folders aren't followed: what is in there isn't the
/// session's, or it's listed where it is.
pub(crate) fn walk_files(root: &Path, dir: &Path, names: &Names, out: &mut Vec<FileStat>) {
    let files = names.walk(dir);
    // Most sessions have few, but one can have as many as all others together.
    let threads = if files.len() < 2_000 { 1 } else { crate::util::io_threads() };
    let found = crate::util::par_map(files, threads, |(path, link)| {
        if path.file_name().unwrap_or_default().to_string_lossy().starts_with(ASIDE) {
            return None;
        }
        if link { stat_link(root, dir, &path) } else { stat(root, &path) }
    });
    out.extend(found.into_iter().flatten());
}

/// A link in a session's folder `dir`. One to a file elsewhere counts as that
/// file: its content belongs to what was said, and may be gone by the time
/// somebody wants the session back.
fn stat_link(root: &Path, dir: &Path, path: &Path) -> Option<FileStat> {
    let real = path.canonicalize().ok();
    let inside = real.and_then(|to| Some(to.strip_prefix(dir.canonicalize().ok()?).ok()?.to_path_buf()));
    let text = match inside {
        // Without the place of the folder, so that it also works where that is another.
        Some(to) => way(path.strip_prefix(dir).ok()?.parent()?, &to),
        None => match stat(root, path) {
            Some(file) => return Some(file),
            None => std::fs::read_link(path).ok()?.into_os_string().into_string().ok()?,
        },
    };
    let rel = path.strip_prefix(root).ok()?.to_string_lossy().replace('\\', "/");
    Some(FileStat { rel, size: 0, mtime: 0, link: Some(text) })
}

/// The way from one folder to a place, both in the same folder.
fn way(from: &Path, to: &Path) -> String {
    let (from, to): (Vec<_>, Vec<_>) = (from.components().collect(), to.components().collect());
    let same = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let up = from[same..].iter().map(|_| "..".to_string());
    let parts: Vec<String> = up.chain(to[same..].iter().map(|c| c.as_os_str().to_string_lossy().into_owned())).collect();
    if parts.is_empty() { ".".into() } else { parts.join("/") }
}

pub fn is_link(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink())
}

/// The folder that a session has for itself, if this is one of its files
/// (which may lie beside it). Relative to the root, as `rel`.
fn own_dir(agent: AgentKind, id: &str, rel: &str) -> Option<String> {
    let parts: Vec<&str> = rel.split('/').collect();
    match agent {
        // <project>/<id>.jsonl and <project>/<id>/…
        AgentKind::Claude => {
            let at = parts.iter().position(|p| p.strip_suffix(".jsonl").unwrap_or(p) == id)?;
            Some([&parts[..at], &[id]].concat().join("/"))
        }
        // conversations/<id>.db, brain/<id>/… and annotations/<id>…, also of the threads it started.
        AgentKind::Agy => match parts[..] {
            ["conversations", name] => Some(format!("brain/{}", name.split_once(".db").or(name.split_once(".pb")).map_or(name, |n| n.0))),
            [top, name, _, ..] => Some(format!("{top}/{name}")),
            _ => None,
        },
        AgentKind::Codex => None,
    }
}

/// The folders on this computer that belong to this session alone.
pub fn own_dirs(root: &Root, found: &Found) -> Vec<PathBuf> {
    let dirs: std::collections::BTreeSet<String> = found.files.iter().filter_map(|f| own_dir(root.agent, &found.id, &f.rel)).collect();
    dirs.into_iter().map(|d| root.path.join(d)).filter(|d| d.is_dir()).collect()
}

/// A link to a folder on the way from the session's own folder, this one
/// included, to one of its files: that file is somewhere else.
pub fn link_on_the_way(root: &Root, id: &str, rel: &str) -> Option<PathBuf> {
    let top = root.path.join(own_dir(root.agent, id, rel)?);
    let path = root.path.join(rel);
    let on_the_way = path.ancestors().skip(1).take_while(|d| d.starts_with(&top)).find(|d| is_link(d));
    on_the_way.map(Path::to_path_buf)
}

/// What can't be read in a session's folders. Without it the session isn't whole.
pub fn unread_in(root: &Root, found: &Found) -> Option<(PathBuf, std::io::Error)> {
    let failed = |path: &Path, e: std::io::Error| (e.kind() != std::io::ErrorKind::NotFound).then(|| (path.to_path_buf(), e));
    own_dirs(root, found).iter().flat_map(|dir| walkdir::WalkDir::new(dir).into_iter().map(move |e| (dir, e))).find_map(|(dir, e)| match e {
        Ok(e) if e.path_is_symlink() => match std::fs::read_link(e.path()) {
            Ok(to) if to.to_str().is_none() => failed(e.path(), std::io::ErrorKind::InvalidData.into()),
            Ok(_) => None,
            Err(err) => failed(e.path(), err),
        },
        // One may list a folder and still not get at what is in it.
        Ok(e) => e.path().symlink_metadata().err().and_then(|err| failed(e.path().parent().unwrap_or(dir), err)),
        Err(e) => {
            let path = e.path().unwrap_or(dir).to_path_buf();
            failed(&path, e.into_io_error()?)
        }
    })
}

/// Make a link as `FileStat::link` has it. `dir`: it leads to a folder.
pub fn make_link(to: &str, at: &Path, dir: bool) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        // It doesn't get past the other slash in a link.
        let to = to.replace('/', "\\");
        if dir { std::os::windows::fs::symlink_dir(to, at) } else { std::os::windows::fs::symlink_file(to, at) }
    }
    #[cfg(not(windows))]
    {
        let _ = dir;
        std::os::unix::fs::symlink(to, at)
    }
}

/// Remove a file or a link, never what the link leads to.
pub fn remove_file(path: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileTypeExt;
        if path.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink_dir()) {
            return std::fs::remove_dir(path);
        }
    }
    std::fs::remove_file(path)
}

/// Files hibernut puts next to a session's own while it wakes or hibernates
/// it. Never part of the session.
pub(crate) const ASIDE: &str = ".hibernut-";

#[cfg(test)]
mod tests {
    use super::*;

    fn write(p: &Path, body: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, body).unwrap();
    }

    fn same(a: Option<Found>, b: Option<Found>) {
        let key = |f: Option<Found>| {
            f.map(|mut f| {
                f.files.sort_by(|x, y| x.rel.cmp(&y.rel));
                (f.id, f.files)
            })
        };
        assert_eq!(key(a), key(b));
    }

    #[test]
    fn discover_one_matches_discover() {
        let dir = tempfile::tempdir().unwrap();
        let c = Root { label: "claude".into(), agent: AgentKind::Claude, path: dir.path().join("claude") };
        write(&c.path.join("-w-app/s1.jsonl"), "{}\n");
        write(&c.path.join("-w-app/s1/subagents/x.jsonl"), "{}\n");
        write(&c.path.join("-w-other/s2.jsonl"), "{}\n");
        let a = Root { label: "agy-cli".into(), agent: AgentKind::Agy, path: dir.path().join("agy") };
        let id = "0123456789abcdef0123456789abcdef";
        write(&a.path.join(format!("conversations/{id}.db")), "x");
        write(&a.path.join(format!("brain/{id}/notes.md")), "x");
        write(&a.path.join(format!("annotations/{id}.pb")), "x");
        let id2 = "fedcba9876543210fedcba9876543210";
        write(&a.path.join(format!("brain/{id2}/only.md")), "x");
        // The old format, alone and together with other files.
        write(&a.path.join("conversations/old.pb"), "x");
        write(&a.path.join(format!("conversations/{id2}.pb")), "x");
        for root in [&c, &a] {
            let all = discover(root).unwrap();
            assert!(!all.is_empty());
            for f in &all {
                same(discover_one(root, &f.id), Some(f.clone()));
            }
            assert!(discover_one(root, "missing").is_none());
            assert!(discover_one(root, "../x").is_none());
        }
        let mut found: Vec<(String, usize)> = discover(&a).unwrap().into_iter().map(|f| (f.id, f.files.len())).collect();
        found.sort();
        assert_eq!(found, [(id.to_string(), 3), (id2.to_string(), 2), ("old".into(), 1)]);
    }

    /// Threads belong to the conversation it all began with, by the notes beside
    /// it or by the database. Looking for one session finds the same.
    #[test]
    fn threads_of_antigravity() {
        let dir = tempfile::tempdir().unwrap();
        let root = Root { label: "agy-ide".into(), agent: AgentKind::Agy, path: dir.path().into() };
        // The number of each thread, and of the one that started it: 8 and 9 each other.
        let (noted, in_db) = ([(1, 2), (2, 3)], [(1, 4), (0, 5), (5, 6), (8, 9), (9, 8)]);
        let id = |n: u32| format!("5a5a5a5a-1111-4222-8333-{n:012}");
        for n in [1, 2, 3, 4, 6, 7, 8, 9] {
            write(&root.path.join(format!("conversations/{}.db", id(n))), "x");
        }
        for (by, thread) in noted {
            write(&root.path.join(format!("brain/{}/.system_generated/subagents/{}.json", id(by), id(thread))), "{}");
        }
        let db = rusqlite::Connection::open(root.path.join("conversation_summaries.db")).unwrap();
        db.execute_batch("CREATE TABLE conversation_summaries(conversation_id TEXT, parent_conversation_id TEXT)").unwrap();
        for (by, thread) in in_db {
            db.execute("INSERT INTO conversation_summaries VALUES(?, ?)", [id(thread), id(by)]).unwrap();
        }
        let found = discover(&root).unwrap();
        let mut own: Vec<(String, usize)> = found.iter().map(|f| (f.id.clone(), f.files.iter().filter(|s| s.rel.starts_with("conversations/")).count())).collect();
        own.sort();
        // 5 isn't here, nor who started it; 6 stands on its own then.
        assert_eq!(own, [(id(1), 4), (id(6), 1), (id(7), 1), (id(8), 1), (id(9), 1)]);
        for f in found {
            same(discover_one(&root, &f.id), Some(f));
        }
        assert!(discover_one(&root, &id(4)).is_none());
        // What a thread says doesn't pass for what the conversation says.
        let log = |n| format!("brain/{}/.system_generated/logs/transcript.jsonl", id(n));
        assert_eq!(primary_file(AgentKind::Agy, &id(1), &[log(2), log(1)]), Some(log(1)));
        assert_eq!(primary_file(AgentKind::Agy, &id(1), &[log(2)]), None);

        // 6 and 7 both have a note of 11, as after a folder was copied: it is
        // nobody's. That 2 notes 3, too, changes nothing.
        write(&root.path.join(format!("conversations/{}.db", id(11))), "x");
        for (by, thread) in [(6, 11), (7, 11), (1, 3)] {
            write(&root.path.join(format!("brain/{}/.system_generated/subagents/{}.json", id(by), id(thread))), "{}");
        }
        // Folders alone are no conversation: 5 still isn't here.
        std::fs::create_dir_all(root.path.join(format!("brain/{}/.tempmediaStorage", id(5)))).unwrap();
        let found = discover(&root).unwrap();
        let own: Vec<String> = found.iter().map(|f| f.id.clone()).collect();
        assert_eq!(own, [1, 6, 7, 8, 9, 11].map(id));
        for f in found {
            assert!(f.id == id(11) || !f.files.iter().any(|s| s.rel == format!("conversations/{}.db", id(11))));
            same(discover_one(&root, &f.id), Some(f));
        }
    }

    #[test]
    fn resume_commands() {
        const ID: &str = "aaaaaaaa-1111-4222-8333-000000000001";
        let home = dirs::home_dir().unwrap();
        let root = |label: &str, path: PathBuf| Root { label: label.into(), agent: agent_of_label(label).unwrap(), path };
        let both = |root: &Root, project: &str| [Shell::Posix, Shell::PowerShell].map(|sh| resume_command(sh, root, ID, project).unwrap());

        for dir in [".claude/projects", ".claude", ".claude/projects/"] {
            let claude = root("claude", home.join(dir));
            assert_eq!(both(&claude, "/w/app"), [
                format!("cd /w/app && claude --resume {ID}"),
                format!("Set-Location -LiteralPath '/w/app' -ErrorAction Stop; if ($?) {{ claude --resume {ID} }}"),
            ]);
        }
        let claude = root("claude", home.join(".claude/projects"));
        assert_eq!(both(&claude, "")[0], format!("claude --resume {ID}"));
        assert_eq!(both(&claude, "")[1], format!("claude --resume {ID}"));
        // Nothing in a folder's name is taken for anything else.
        let [sh, ps] = both(&claude, "/w/it's $HOME `x` \"项目\" ’;");
        assert_eq!(sh, format!("cd '/w/it'\\''s $HOME `x` \"项目\" ’;' && claude --resume {ID}"));
        assert_eq!(ps, format!("Set-Location -LiteralPath '/w/it''s $HOME `x` \"项目\" ’’;' -ErrorAction Stop; if ($?) {{ claude --resume {ID} }}"));

        // A folder of its own is named, and only for this one command.
        let claude = root("claude", "/data/my claude/projects".into());
        assert_eq!(both(&claude, "/w/app"), [
            format!("cd /w/app && CLAUDE_CONFIG_DIR='/data/my claude' claude --resume {ID}"),
            format!("Set-Location -LiteralPath '/w/app' -ErrorAction Stop; if ($?) {{ & {{ $was = $env:CLAUDE_CONFIG_DIR; $env:CLAUDE_CONFIG_DIR = '/data/my claude'; try {{ claude --resume {ID} }} finally {{ $env:CLAUDE_CONFIG_DIR = $was }} }} }}"),
        ]);
        let codex = root("codex", home.join(".codex"));
        assert_eq!(both(&codex, "/w/app"), [format!("codex resume {ID}"), format!("codex resume {ID}")]);
        let codex = root("codex", "/data/数据".into());
        assert_eq!(both(&codex, "/w/app"), [
            format!("CODEX_HOME='/data/数据' codex resume {ID}"),
            format!("& {{ $was = $env:CODEX_HOME; $env:CODEX_HOME = '/data/数据'; try {{ codex resume {ID} }} finally {{ $env:CODEX_HOME = $was }} }}"),
        ]);

        let agy = root("agy-cli", home.join(".gemini/antigravity-cli"));
        assert_eq!(both(&agy, "/w/app")[0], format!("cd /w/app && agy --resume {ID}"));
        assert_eq!(both(&agy, "/w/app")[1], format!("Set-Location -LiteralPath '/w/app' -ErrorAction Stop; if ($?) {{ agy --resume {ID} }}"));
        assert_eq!(resume_command(Shell::Posix, &root("agy-ide", home.join(".gemini/antigravity")), ID, "/w/app"), None);
    }

    /// The outer folder may be given too, and one that has another name can't be passed on.
    #[test]
    fn claude_config_dir() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("outer/projects")).unwrap();
        std::fs::create_dir_all(tmp.path().join("sessions")).unwrap();
        let outer = tmp.path().join("outer");
        assert_eq!(claude::config_dir(&outer), Some(&*outer));
        assert_eq!(claude::config_dir(&outer.join("projects")), Some(&*outer));
        assert_eq!(claude::config_dir(&tmp.path().join("sessions")), None);
    }

    /// What a shell makes of it is what was meant.
    #[cfg(unix)]
    #[test]
    fn the_shell_reads_it_the_same() {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().canonicalize().unwrap().join("it's $HOME `id` \"项目\" & more");
        let store = tmp.path().join("a $(id) store/projects");
        let bin = tmp.path().join("bin/claude");
        std::fs::create_dir_all(&project).unwrap();
        write(&bin, "#!/bin/sh\nprintf '%s\\n' \"$PWD\" \"$CLAUDE_CONFIG_DIR\" \"$@\"\n");
        std::fs::set_permissions(&bin, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let root = Root { label: "claude".into(), agent: AgentKind::Claude, path: store.clone() };
        let cmd = resume_command(Shell::Posix, &root, "s-1", project.to_str().unwrap()).unwrap();
        let path = format!("{}:/usr/bin:/bin", bin.parent().unwrap().display());
        let out = std::process::Command::new("/bin/sh").args(["-c", &format!("{cmd}; echo \"after=$CLAUDE_CONFIG_DIR\"")]).env("PATH", path).env_remove("CLAUDE_CONFIG_DIR").output().unwrap();
        let want = format!("{}\n{}\n--resume\ns-1\nafter=\n", project.display(), store.parent().unwrap().display());
        assert_eq!(String::from_utf8_lossy(&out.stdout), want, "{}", String::from_utf8_lossy(&out.stderr));
    }

    /// The same with the PowerShell that comes with Windows.
    #[cfg(windows)]
    #[test]
    fn powershell_reads_it_the_same() {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("it's $HOME `x` 项目 ’ & more");
        let store = tmp.path().join("a $(id) store\\projects");
        let (bin, out) = (tmp.path().join("bin"), tmp.path().join("out.txt"));
        std::fs::create_dir_all(&project).unwrap();
        write(&bin.join("claude.ps1"), "[IO.File]::WriteAllLines($env:TEST_OUT, [string[]](@((Get-Location).ProviderPath, $env:CLAUDE_CONFIG_DIR) + $args))");
        let root = Root { label: "claude".into(), agent: AgentKind::Claude, path: store.clone() };
        let cmd = resume_command(Shell::PowerShell, &root, "s-1", project.to_str().unwrap()).unwrap();
        // With the mark that tells 5.1 it is UTF-8.
        let script = tmp.path().join("run.ps1");
        write(&script, &format!("\u{feff}{cmd}\n[IO.File]::AppendAllText($env:TEST_OUT, \"after=$env:CLAUDE_CONFIG_DIR\")\n"));
        let path = std::env::join_paths(std::iter::once(bin).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap()))).unwrap();
        let run = std::process::Command::new("powershell")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(&script)
            .envs([("PATH", path.as_os_str()), ("TEST_OUT", out.as_os_str())])
            .env_remove("CLAUDE_CONFIG_DIR")
            .output()
            .unwrap();
        let got = std::fs::read_to_string(&out).unwrap_or_default();
        let (place, rest) = got.split_once("\r\n").unwrap_or_else(|| panic!("{got:?}\n{}", String::from_utf8_lossy(&run.stderr)));
        // It may write a short name (`RUNNER~1`) out in full.
        assert_eq!(Path::new(place).canonicalize().unwrap(), project.canonicalize().unwrap());
        assert_eq!(rest, format!("{}\r\n--resume\r\ns-1\r\nafter=", store.parent().unwrap().display()));
    }
}
