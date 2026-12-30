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

use crate::config::Config;
use anyhow::Result;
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
/// (`HIBERNUT_CLAUDE_DIR`, `HIBERNUT_CODEX_DIR` / `CODEX_HOME`, `HIBERNUT_AGY_CLI_DIR`, `HIBERNUT_AGY_IDE_DIR`).
pub fn roots(cfg: &Config) -> Vec<Root> {
    let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
    let pick = |env: &str, set: &Option<PathBuf>, default: PathBuf| -> PathBuf {
        std::env::var_os(env)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| set.clone())
            .unwrap_or(default)
    };
    let mut out = vec![];
    if cfg.agents.claude {
        out.push(Root {
            label: "claude".into(),
            agent: AgentKind::Claude,
            path: pick("HIBERNUT_CLAUDE_DIR", &cfg.agents.claude_dir, home.join(".claude/projects")),
        });
    }
    if cfg.agents.codex {
        let codex_default = std::env::var_os("CODEX_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".codex"));
        out.push(Root {
            label: "codex".into(),
            agent: AgentKind::Codex,
            path: pick("HIBERNUT_CODEX_DIR", &cfg.agents.codex_dir, codex_default),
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

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct FileStat {
    /// Path relative to the root, with `/` separators.
    pub rel: String,
    pub size: u64,
    pub mtime: i64,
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
        let mut files = self.files.clone();
        files.sort_by(|a, b| a.rel.cmp(&b.rel));
        for f in files {
            h.update(f.rel.as_bytes());
            h.update(&f.size.to_le_bytes());
            h.update(&f.mtime.to_le_bytes());
        }
        h.finalize().to_hex()[..32].to_string()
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
                m.title = if m.last_reply.is_empty() { fallback() } else { crate::util::one_line(&m.last_reply, 40) };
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
        AgentKind::Codex => files.first().cloned(),
        AgentKind::Agy => files
            .iter()
            .find(|f| f.ends_with("transcript_full.jsonl"))
            .or_else(|| files.iter().find(|f| f.ends_with("transcript.jsonl")))
            .cloned(),
    }
}

/// Command to continue a session in its own tool, if it has one.
pub fn resume_command(agent: AgentKind, id: &str, project: &str) -> Option<String> {
    match agent {
        AgentKind::Claude if !project.is_empty() => Some(format!("cd {} && claude --resume {}", shell_quote(project), id)),
        AgentKind::Claude => Some(format!("claude --resume {id}")),
        AgentKind::Codex => Some(format!("codex resume {id}")),
        AgentKind::Agy => None,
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
    Some(FileStat { rel, size: meta.len(), mtime: crate::util::mtime_ms(&meta) })
}

/// All regular files under `dir` (recursively), relative to `root`.
pub(crate) fn walk_files(root: &Path, dir: &Path, out: &mut Vec<FileStat>) {
    for entry in walkdir::WalkDir::new(dir).follow_links(true).into_iter().flatten() {
        if entry.file_type().is_file() && !entry.file_name().to_string_lossy().starts_with(ASIDE) {
            if let Some(s) = stat(root, entry.path()) {
                out.push(s);
            }
        }
    }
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
        for root in [&c, &a] {
            let all = discover(root).unwrap();
            assert!(!all.is_empty());
            for f in &all {
                same(discover_one(root, &f.id), Some(f.clone()));
            }
            assert!(discover_one(root, "missing").is_none());
            assert!(discover_one(root, "../x").is_none());
        }
    }
}
