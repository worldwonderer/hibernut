//! Codex: `~/.codex/sessions/YYYY/MM/DD/rollout-<time>-<id>.jsonl[.zst]` and
//! `~/.codex/archived_sessions/`. Thread names live in `session_index.jsonl`.

use super::{stat, Found, Meta, Root};
use anyhow::Result;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

pub fn discover(root: &Root) -> Result<Vec<Found>> {
    let mut out: Vec<Found> = vec![];
    let mut children: Vec<(String, super::FileStat)> = vec![];

    let mut scan_dirs: Vec<(PathBuf, usize)> = vec![];
    for sub in ["sessions", "archived_sessions"] {
        let dir = root.path.join(sub);
        if dir.is_dir() {
            scan_dirs.push((dir, 6));
        }
    }
    if scan_dirs.is_empty() {
        // `root.path` itself may be `.codex/sessions` or a flat/date-tree rollout directory.
        scan_dirs.push((root.path.clone(), 6));
    } else {
        // Also support top-level `rollout-*.jsonl` or `YYYY/MM/DD` placed directly in `root.path`
        // without walking unrelated `.codex` runtime caches.
        scan_dirs.push((root.path.clone(), 1));
        if let Ok(entries) = std::fs::read_dir(&root.path) {
            for e in entries.flatten() {
                let s = e.file_name();
                let s = s.to_string_lossy();
                if s.len() == 4 && s.bytes().all(|b| b.is_ascii_digit()) && e.path().is_dir() {
                    scan_dirs.push((e.path(), 5));
                }
            }
        }
    }

    let mut seen_paths: HashSet<PathBuf> = HashSet::new();
    let mut rollouts: Vec<(Option<String>, bool, PathBuf)> = vec![];
    for (dir, depth) in scan_dirs {
        for entry in walkdir::WalkDir::new(&dir).follow_links(true).max_depth(depth).into_iter().flatten() {
            if !entry.file_type().is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy();
            if !name.starts_with("rollout-") || name.starts_with(super::ASIDE) {
                continue;
            }
            let has_uuid = has_uuid_in_name(&name);
            let name_id = id_from_name(&name);
            let path = entry.into_path();
            if seen_paths.insert(path.clone()) {
                rollouts.push((name_id, has_uuid, path));
            }
        }
    }

    let kinds = crate::util::par_map(rollouts, crate::util::io_threads(), |(name_id, has_uuid, path)| {
        let s = stat(&root.path, &path)?;
        let info = cached_info(&path);
        let id = if has_uuid {
            name_id?
        } else {
            info.meta_id.or(name_id)?
        };
        Some((id, s, info.kind))
    });
    let mut seen_ids: HashMap<String, usize> = HashMap::new();
    for (id, s, kind) in kinds.into_iter().flatten() {
        match kind {
            Kind::Session => {
                if let Some(&idx) = seen_ids.get(&id) {
                    if !out[idx].files.iter().any(|f| f.rel == s.rel) {
                        out[idx].files.push(s);
                    }
                } else {
                    seen_ids.insert(id.clone(), out.len());
                    out.push(Found { agent: root.agent, root: root.label.clone(), id, files: vec![s] });
                }
            }
            Kind::Child(parent) => children.push((parent, s)),
            Kind::Background => {}
        }
    }
    // Threads a session spawned travel with it (backed up, hibernated and
    // woken together), the way Codex shows them under their parent.
    let at: HashMap<String, usize> = out.iter().enumerate().map(|(i, f)| (f.id.clone(), i)).collect();
    for (parent, s) in children {
        if let Some(&i) = at.get(&parent) {
            out[i].files.push(s);
        }
    }
    Ok(out)
}

#[derive(Clone)]
struct RolloutInfo {
    kind: Kind,
    meta_id: Option<String>,
}

/// A rollout's first line never changes (the file is only appended to), so
/// remember what each one is instead of re-reading it on every scan.
fn cached_info(path: &Path) -> RolloutInfo {
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<std::path::PathBuf, RolloutInfo>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(info) = cache.lock().unwrap().get(path) {
        return info.clone();
    }
    let (info, sure) = info_of(path);
    // Codex may still be writing the first line; only remember a full one.
    if sure {
        cache.lock().unwrap().insert(path.to_path_buf(), info.clone());
    }
    info
}

fn cached_kind(path: &Path) -> Kind {
    cached_info(path).kind
}

/// The thread that spawned this rollout's thread, if one did.
pub(crate) fn parent_thread(path: &Path) -> Option<String> {
    match cached_kind(path) {
        Kind::Child(p) => Some(p),
        _ => None,
    }
}

#[derive(Clone)]
enum Kind {
    /// Something you started in Codex (the app, the IDE or the CLI).
    Session,
    /// A thread spawned by another session.
    Child(String),
    /// `codex exec`, MCP calls, reviewers and other helpers that Codex itself
    /// doesn't list as conversations. Left alone.
    Background,
}

/// What a rollout is, from its first line (`session_meta`), and whether
/// that line was complete (if not, the answer is only a guess for now).
fn info_of(path: &Path) -> (RolloutInfo, bool) {
    use std::io::BufRead;
    let default = || RolloutInfo { kind: Kind::Session, meta_id: None };
    let Ok(f) = std::fs::File::open(path) else { return (default(), false) };
    let mut line = String::new();
    let read = if path.extension().is_some_and(|e| e == "zst") {
        match zstd::stream::read::Decoder::new(f) {
            Ok(d) => std::io::BufReader::new(std::io::Read::take(d, 4 << 20)).read_line(&mut line),
            Err(e) => Err(e),
        }
    } else {
        std::io::BufReader::new(std::io::Read::take(f, 4 << 20)).read_line(&mut line)
    };
    if read.is_err() || !line.ends_with('\n') {
        return (default(), false);
    }
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) else { return (default(), false) };
    if v["type"] != "session_meta" {
        return (default(), true);
    }
    let meta_id = v["payload"]["id"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.contains(['/', '\\']))
        .map(str::to_string);
    (RolloutInfo { kind: source_kind(&v["payload"]["source"]), meta_id }, true)
}

/// "subagent" or "background" for rollouts that aren't conversations of their own.
pub(crate) fn source_name(source: &serde_json::Value) -> &'static str {
    match source_kind(source) {
        Kind::Session => "",
        Kind::Child(_) => "subagent",
        Kind::Background => "background",
    }
}

fn source_kind(source: &serde_json::Value) -> Kind {
    match source {
        serde_json::Value::String(s) if s == "exec" || s == "mcp" => Kind::Background,
        serde_json::Value::Object(o) if o.contains_key("subagent") => {
            match o["subagent"]["thread_spawn"]["parent_thread_id"].as_str() {
                Some(p) => Kind::Child(p.to_string()),
                None => Kind::Background,
            }
        }
        _ => Kind::Session,
    }
}

fn is_ascii_uuid_36(b: &[u8]) -> bool {
    if b.len() != 36 {
        return false;
    }
    for (i, &ch) in b.iter().enumerate() {
        if matches!(i, 8 | 13 | 18 | 23) {
            if ch != b'-' {
                return false;
            }
        } else if !ch.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

fn trailing_uuid(rest: &str) -> Option<&str> {
    let b = rest.as_bytes();
    if b.len() == 36 && is_ascii_uuid_36(b) {
        return std::str::from_utf8(b).ok();
    }
    if b.len() > 36 && b[b.len() - 37] == b'-' && is_ascii_uuid_36(&b[b.len() - 36..]) {
        return std::str::from_utf8(&b[b.len() - 36..]).ok();
    }
    None
}

fn has_uuid_in_name(name: &str) -> bool {
    let stem = name.strip_suffix(".zst").unwrap_or(name);
    let Some(stem) = stem.strip_suffix(".jsonl") else { return false };
    let Some(rest) = stem.strip_prefix("rollout-") else { return false };
    trailing_uuid(rest).is_some()
}

fn strip_rollout_timestamp(rest: &str) -> &str {
    let b = rest.as_bytes();
    let is_d = |idx: usize| b.get(idx).is_some_and(u8::is_ascii_digit);
    let has_date = b.len() >= 10
        && (0..4).all(is_d)
        && b[4] == b'-'
        && is_d(5)
        && is_d(6)
        && b[7] == b'-'
        && is_d(8)
        && is_d(9);
    if !has_date {
        return rest;
    }
    if b.len() >= 19
        && matches!(b[10], b'T' | b't' | b'_' | b'-')
        && is_d(11)
        && is_d(12)
        && matches!(b[13], b'-' | b':')
        && is_d(14)
        && is_d(15)
        && matches!(b[16], b'-' | b':')
        && is_d(17)
        && is_d(18)
    {
        let mut pos = 19;
        if b.get(pos) == Some(&b'.') {
            let mut p2 = pos + 1;
            while b.get(p2).is_some_and(u8::is_ascii_digit) {
                p2 += 1;
            }
            if p2 > pos + 1 {
                pos = p2;
            }
        }
        if matches!(b.get(pos), Some(b'Z' | b'z')) {
            pos += 1;
        }
        if b.get(pos) == Some(&b'-') {
            return &rest[pos + 1..];
        }
    }
    if b.get(10) == Some(&b'-') {
        return &rest[11..];
    }
    rest
}

/// Extract session ID from `rollout-<time>-<uuid>.jsonl[.zst]` or short/synthetic
/// `rollout-[YYYY-MM-DD[THH-MM-SS]-]<id>.jsonl[.zst]` safely (never panicking on multibyte UTF-8).
pub fn id_from_name(name: &str) -> Option<String> {
    let stem = name.strip_suffix(".zst").unwrap_or(name);
    let stem = stem.strip_suffix(".jsonl")?;
    let rest = stem.strip_prefix("rollout-")?;
    if let Some(uuid) = trailing_uuid(rest) {
        return Some(uuid.to_string());
    }
    let id = strip_rollout_timestamp(rest).trim();
    if id.is_empty() || id.contains(['/', '\\']) {
        return None;
    }
    Some(id.to_string())
}

/// id → latest thread name.
pub fn thread_names(root: &Path) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let idx_path = {
        let direct = root.join("session_index.jsonl");
        if direct.is_file() {
            Some(direct)
        } else if root.file_name().is_some_and(|n| n == "sessions") {
            root.parent().map(|p| p.join("session_index.jsonl")).filter(|p| p.is_file())
        } else {
            None
        }
    };
    if let Some(p) = idx_path {
        if let Ok(text) = std::fs::read_to_string(p) {
            for line in text.lines() {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(line) {
                    if let (Some(id), Some(name)) = (v["id"].as_str(), v["thread_name"].as_str()) {
                        if !name.is_empty() {
                            map.insert(id.to_string(), name.to_string());
                        }
                    }
                }
            }
        }
    }
    map
}

pub fn describe(root: &Root, found: &Found, names: &HashMap<String, String>) -> Result<(Meta, String)> {
    let f = found.files.first().ok_or_else(|| anyhow::anyhow!("empty"))?;
    let mut parsed = crate::transcript::parse_file(root.agent, &root.path.join(&f.rel), crate::transcript::SUMMARY_BUDGET)?;
    if let Some(name) = names.get(&found.id) {
        parsed.meta.title = name.clone();
        parsed.meta.title_derived = false;
    }
    let text = crate::transcript::search_text(&parsed.turns, 200_000);
    Ok((parsed.meta, text))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sources() {
        let k = |j: &str| source_kind(&serde_json::from_str(j).unwrap());
        assert!(matches!(k(r#""vscode""#), Kind::Session));
        assert!(matches!(k(r#""cli""#), Kind::Session));
        assert!(matches!(k("null"), Kind::Session));
        assert!(matches!(k(r#""exec""#), Kind::Background));
        assert!(matches!(k(r#""mcp""#), Kind::Background));
        assert!(matches!(k(r#"{"subagent":"review"}"#), Kind::Background));
        assert!(matches!(k(r#"{"subagent":{"other":"guardian"}}"#), Kind::Background));
        assert!(matches!(k(r#"{"subagent":{"thread_spawn":{"parent_thread_id":"p1","depth":1}}}"#), Kind::Child(p) if p == "p1"));
    }

    #[test]
    fn half_written_first_line_is_not_remembered() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("rollout-x.jsonl");
        let meta = r#"{"type":"session_meta","payload":{"source":"exec"}}"#;
        std::fs::write(&p, &meta[..20]).unwrap();
        assert!(matches!(cached_kind(&p), Kind::Session));
        std::fs::write(&p, format!("{meta}\n")).unwrap();
        assert!(matches!(cached_kind(&p), Kind::Background));
        std::fs::write(&p, "").unwrap();
        assert!(matches!(cached_kind(&p), Kind::Background), "a full line is remembered");
    }

    #[test]
    fn ids() {
        assert_eq!(
            id_from_name("rollout-2026-12-11T06-09-59-01a26570-7a00-7bc2-8cec-53bd8be7a328.jsonl").as_deref(),
            Some("01a26570-7a00-7bc2-8cec-53bd8be7a328")
        );
        assert_eq!(
            id_from_name("rollout-2026-11-13T14-25-53-01a1d704-6ce0-70a1-9b5b-6a85ee986a04.jsonl.zst").as_deref(),
            Some("01a1d704-6ce0-70a1-9b5b-6a85ee986a04")
        );
        assert_eq!(id_from_name("rollout-2026-11-15-test1.jsonl").as_deref(), Some("test1"));
        assert_eq!(id_from_name("rollout-2026-11-15T09-30-00-demo-2.jsonl").as_deref(), Some("demo-2"));
        assert_eq!(id_from_name("rollout-x.jsonl.zst").as_deref(), Some("x"));
        // Multibyte UTF-8 exceeding 36 bytes must never panic on non-char boundaries.
        assert_eq!(
            id_from_name("rollout-2026-11-15-中文多字节测试会话标识符名称很长不会崩溃.jsonl").as_deref(),
            Some("中文多字节测试会话标识符名称很长不会崩溃")
        );
        assert!(id_from_name("rollout-.jsonl").is_none());
        assert!(id_from_name("rollout-2026-11-15-.jsonl").is_none());
        assert!(id_from_name("session_index.jsonl").is_none());
    }

    #[test]
    fn discover_supports_sessions_root_short_ids_and_meta_id() {
        let tmp = tempfile::tempdir().unwrap();
        let codex_home = tmp.path().join(".codex");
        let sess_dir = codex_home.join("sessions/2026/11/15");
        std::fs::create_dir_all(&sess_dir).unwrap();

        let uuid = "019a1111-2222-7333-8444-555555555555";
        std::fs::write(
            sess_dir.join(format!("rollout-2026-11-15T09-00-00-{uuid}.jsonl")),
            format!("{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"{uuid}\",\"cwd\":\"/w/a\"}}}}\n"),
        )
        .unwrap();
        std::fs::write(
            sess_dir.join("rollout-2026-11-15-short1.jsonl"),
            "{\"type\":\"session_meta\",\"payload\":{\"id\":\"short1\",\"cwd\":\"/w/b\"}}\n",
        )
        .unwrap();
        std::fs::write(
            sess_dir.join("rollout-2026-11-15-alias.jsonl"),
            "{\"type\":\"session_meta\",\"payload\":{\"id\":\"meta-canonical-id\",\"cwd\":\"/w/c\"}}\n",
        )
        .unwrap();

        // Works both when root points to `.codex` AND when root points directly to `.codex/sessions`!
        for path in [codex_home.clone(), codex_home.join("sessions")] {
            let root = Root { label: "codex".into(), agent: crate::agents::AgentKind::Codex, path };
            let mut found = discover(&root).unwrap();
            found.sort_by(|a, b| a.id.cmp(&b.id));
            let ids: Vec<&str> = found.iter().map(|f| f.id.as_str()).collect();
            assert_eq!(ids, vec![uuid, "meta-canonical-id", "short1"]);
        }
    }
}
