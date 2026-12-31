//! Codex: `~/.codex/sessions/YYYY/MM/DD/rollout-<time>-<id>.jsonl[.zst]` and
//! `~/.codex/archived_sessions/`. Thread names live in `session_index.jsonl`.
//!
//! A thread can have several rollouts: when an earlier prompt is edited, Codex
//! goes on in a new file, `rollout-<time>-<id>_<rollout id>.jsonl`. Neither that
//! nor a fork repeats what was said before; both point to it (see `Base`).

use super::{stat, Found, Meta, Root};
use anyhow::Result;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

pub fn discover(root: &Root) -> Result<Vec<Found>> {
    discover_all(root, &mut vec![])
}

/// Also hands back the folders that are there but can't be read.
pub fn discover_all(root: &Root, unread: &mut Vec<(PathBuf, std::io::Error)>) -> Result<Vec<Found>> {
    let mut out: Vec<Found> = vec![];
    let mut children: Vec<(String, String, super::FileStat)> = vec![];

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
    // A link to something in there would show the same rollout under two names.
    let walked: Vec<PathBuf> = scan_dirs.iter().filter(|d| d.1 > 1).filter_map(|d| d.0.canonicalize().ok()).collect();
    let once = |e: &walkdir::DirEntry| e.depth() == 0 || !e.path_is_symlink() || !e.path().canonicalize().is_ok_and(|to| walked.iter().any(|d| to.starts_with(d)));
    for (dir, depth) in scan_dirs {
        for entry in walkdir::WalkDir::new(&dir).follow_links(true).max_depth(depth).into_iter().filter_entry(once) {
            let entry = match entry {
                Ok(e) => e,
                Err(e) => {
                    let path = e.path().unwrap_or(&dir).to_path_buf();
                    unread.extend(e.into_io_error().filter(|e| e.kind() != std::io::ErrorKind::NotFound).map(|e| (path, e)));
                    continue;
                }
            };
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
            Kind::Child(parent) => children.push((id, parent, s)),
            Kind::Background => {}
        }
    }
    // Threads a session spawned travel with it (backed up, hibernated and
    // woken together), the way Codex shows them under their parent. So do those
    // that such a thread spawned.
    let at: HashMap<String, usize> = out.iter().enumerate().map(|(i, f)| (f.id.clone(), i)).collect();
    let parents: HashMap<String, String> = children.iter().map(|(id, parent, _)| (id.clone(), parent.clone())).collect();
    for (_, mut parent, s) in children {
        // Not in circles.
        for _ in 0..=parents.len() {
            match (at.get(&parent), parents.get(&parent)) {
                (Some(&i), _) => out[i].files.push(s.clone()),
                (None, Some(p)) => {
                    parent = p.clone();
                    continue;
                }
                _ => {}
            }
            break;
        }
    }
    Ok(out)
}

#[derive(Clone)]
struct RolloutInfo {
    kind: Kind,
    meta_id: Option<String>,
    base: Option<Base>,
}

/// Where the earlier turns of a rollout are: in another one, up to some line.
#[derive(Debug, Clone)]
pub(crate) struct Base {
    /// The last id in that rollout's name.
    rollout: String,
    /// Its lines from this `ordinal` on don't belong to the conversation.
    end: u64,
    /// The thread itself is a fork, so that rollout may be another session's.
    forked: bool,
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
    match std::fs::File::open(path) {
        Ok(f) => read_info(f, path.extension().is_some_and(|e| e == "zst")),
        Err(_) => (RolloutInfo { kind: Kind::Session, meta_id: None, base: None }, false),
    }
}

fn read_info(f: impl std::io::Read, zst: bool) -> (RolloutInfo, bool) {
    use std::io::BufRead;
    let default = || RolloutInfo { kind: Kind::Session, meta_id: None, base: None };
    let mut line = String::new();
    let read = if zst {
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
    // Codex calls it `thread_id`, but it names a rollout.
    let from = &v["payload"]["history_base"];
    let base = from["thread_id"].as_str().filter(|r| !r.is_empty()).map(|r| Base {
        rollout: r.to_string(),
        end: from["end_ordinal_exclusive"].as_u64().unwrap_or(u64::MAX),
        forked: v["payload"]["forked_from_id"].is_string(),
    });
    (RolloutInfo { kind: source_kind(&v["payload"]["source"]), meta_id, base }, true)
}

/// Where a rollout read from a backup goes on from.
pub(crate) fn base_in(f: impl std::io::Read, rel: &str) -> Option<Base> {
    read_info(f, rel.ends_with(".zst")).0.base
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

/// The thread's id, and that of the rollout if it has one of its own:
/// `<thread>` or `<thread>_<rollout>`.
fn trailing_uuids(rest: &str) -> Option<(&str, Option<&str>)> {
    if let Some(id) = trailing_uuid(rest) {
        return Some((id, None));
    }
    let b = rest.as_bytes();
    let at = b.len().checked_sub(37).filter(|&i| b[i] == b'_' && is_ascii_uuid_36(&b[i + 1..]))?;
    Some((trailing_uuid(&rest[..at])?, Some(&rest[at + 1..])))
}

fn has_uuid_in_name(name: &str) -> bool {
    let stem = name.strip_suffix(".zst").unwrap_or(name);
    let Some(stem) = stem.strip_suffix(".jsonl") else { return false };
    let Some(rest) = stem.strip_prefix("rollout-") else { return false };
    trailing_uuids(rest).is_some()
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

/// Extract session ID from `rollout-<time>-<uuid>[_<rollout>].jsonl[.zst]` or short/synthetic
/// `rollout-[YYYY-MM-DD[THH-MM-SS]-]<id>.jsonl[.zst]` safely (never panicking on multibyte UTF-8).
pub fn id_from_name(name: &str) -> Option<String> {
    let stem = name.strip_suffix(".zst").unwrap_or(name);
    let stem = stem.strip_suffix(".jsonl")?;
    let rest = stem.strip_prefix("rollout-")?;
    if let Some((uuid, _)) = trailing_uuids(rest) {
        return Some(uuid.to_string());
    }
    let id = strip_rollout_timestamp(rest).trim();
    if id.is_empty() || id.contains(['/', '\\']) {
        return None;
    }
    Some(id.to_string())
}

fn name_of(rel: &str) -> &str {
    rel.rsplit('/').next().unwrap_or(rel)
}

/// What other rollouts call this one: the id of the thread, or for a file
/// started later, one of its own.
pub fn rollout_id(rel: &str) -> Option<String> {
    let name = name_of(rel);
    let stem = name.strip_suffix(".zst").unwrap_or(name).strip_suffix(".jsonl")?;
    match trailing_uuids(stem) {
        Some((_, Some(own))) => Some(own.to_string()),
        _ => id_from_name(name),
    }
}

pub fn rollout_ids<'a>(rels: impl IntoIterator<Item = &'a str>) -> HashSet<String> {
    rels.into_iter().filter_map(rollout_id).collect()
}

/// Rollouts outside this session that it goes on from: without them Codex
/// can't open it. What its newest file needs comes first.
pub fn needs(root: &Root, found: &Found) -> Vec<String> {
    let own = rollout_ids(found.files.iter().map(|f| f.rel.as_str()));
    let mut rels: Vec<&str> = found.files.iter().map(|f| f.rel.as_str()).collect();
    rels.sort_by_key(|r| std::cmp::Reverse(name_of(r)));
    let mut out: Vec<String> = vec![];
    for base in rels.iter().filter_map(|r| cached_info(&root.path.join(r)).base) {
        if !own.contains(&base.rollout) && !out.contains(&base.rollout) {
            out.push(base.rollout);
        }
    }
    out
}

/// Whether one of a session's files goes on from another of its own that isn't
/// among them.
pub fn lacks_files(root: &Root, found: &Found) -> bool {
    let own = rollout_ids(found.files.iter().map(|f| f.rel.as_str()));
    let bases = found.files.iter().filter_map(|f| cached_info(&root.path.join(&f.rel)).base);
    // The one a fork goes on from may be another session's.
    bases.into_iter().any(|b| (!b.forked || b.rollout == found.id) && !own.contains(&b.rollout))
}

/// The files of the thread itself, without those of threads it started, in the
/// order they were started. One that is there twice (compressed) counts once.
pub fn own_files<'a>(id: &str, rels: &'a [String]) -> Vec<&'a String> {
    let mut own: Vec<&String> = rels.iter().filter(|r| id_from_name(name_of(r)).as_deref() == Some(id)).collect();
    own.sort_by_key(|r| name_of(r));
    let mut seen = HashSet::new();
    own.retain(|r| seen.insert(rollout_id(r)));
    if own.is_empty() {
        // Its name says nothing about the id.
        own.extend(rels.first());
    }
    own
}

/// The files that make up a thread's conversation as it is now, oldest first,
/// each with the `ordinal` to stop before. Which file is the current one is only
/// in Codex's database; it's the newest that no other goes on from. If one in
/// between is missing, all of them in the order they were started.
pub(crate) fn pieces(id: &str, rels: &[String], base_of: impl FnMut(&String) -> Result<Option<Base>>) -> Result<Vec<(String, Option<u64>)>> {
    let own = own_files(id, rels);
    let all = || own.iter().map(|r| (r.to_string(), None)).collect();
    if own.len() < 2 {
        return Ok(all());
    }
    let bases: Vec<Option<Base>> = own.iter().copied().map(base_of).collect::<Result<_>>()?;
    let ids: Vec<Option<String>> = own.iter().map(|r| rollout_id(r)).collect();
    let used = |i: usize| bases.iter().flatten().any(|b| ids[i].as_ref() == Some(&b.rollout));
    let Some(mut at) = (0..own.len()).rev().find(|&i| !used(i)) else { return Ok(all()) };
    let mut out = vec![(own[at].clone(), None)];
    let mut end = u64::MAX;
    while let Some(b) = &bases[at] {
        end = end.min(b.end);
        match ids.iter().position(|i| i.as_ref() == Some(&b.rollout)) {
            Some(i) if out.len() < own.len() => {
                out.push((own[i].clone(), Some(end)));
                at = i;
            }
            // The rest is in the session it was forked from.
            None if b.forked && b.rollout != id => break,
            _ => return Ok(all()),
        }
    }
    out.reverse();
    Ok(out)
}

/// The whole conversation of a session on disk, read into `p`.
pub fn read(root: &Root, found: &Found, mut p: crate::transcript::Parsed) -> Result<crate::transcript::Parsed> {
    let rels: Vec<String> = found.files.iter().map(|f| f.rel.clone()).collect();
    for (rel, end) in pieces(&found.id, &rels, |r| Ok(cached_info(&root.path.join(r)).base))? {
        p.read(root.agent, std::fs::File::open(root.path.join(rel))?, end);
        if p.has_picture() {
            break;
        }
    }
    Ok(p.finish())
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
    let mut parsed = read(root, found, crate::transcript::Parsed::new(crate::transcript::SUMMARY_BUDGET))?;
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

    /// A thread that was spawned may spawn others. All belong to the session.
    #[test]
    fn spawned_by_a_spawned_thread() {
        let dir = tempfile::tempdir().unwrap();
        let day = dir.path().join("sessions/2026/12/01");
        std::fs::create_dir_all(&day).unwrap();
        let id = |n: u32| format!("01a26570-7a00-7bc2-8cec-{n:012}");
        // 5 and 6 started each other, and nobody knows who started 8.
        for (n, by) in [(1, None), (2, Some(1)), (3, Some(2)), (4, Some(3)), (5, Some(6)), (6, Some(5)), (7, None), (8, Some(9))] {
            let source = by.map_or("cli".into(), |by| serde_json::json!({"subagent": {"thread_spawn": {"parent_thread_id": id(by)}}}));
            let line = serde_json::json!({"type": "session_meta", "payload": {"id": id(n), "source": source}});
            std::fs::write(day.join(format!("rollout-2026-12-01T0{n}-00-00-{}.jsonl", id(n))), format!("{line}\n")).unwrap();
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(&day, dir.path().join("sessions/again")).unwrap();
        let root = Root { label: "codex".into(), agent: crate::agents::AgentKind::Codex, path: dir.path().into() };
        let mut found: Vec<(String, usize)> = discover(&root).unwrap().into_iter().map(|f| (f.id, f.files.len())).collect();
        found.sort();
        assert_eq!(found, [(id(1), 4), (id(7), 1)]);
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
        // Started after an earlier prompt was edited: same thread, rollout of its own.
        let (thread, own) = ("01a26570-7a00-7bc2-8cec-53bd8be7a328", "01a26571-0000-7bc2-8cec-53bd8be7a329");
        let edited = format!("rollout-2026-12-11T06-09-59-{thread}_{own}.jsonl.zst");
        assert_eq!((id_from_name(&edited).as_deref(), rollout_id(&format!("sessions/2026/{edited}")).as_deref()), (Some(thread), Some(own)));
        assert_eq!(rollout_id(&format!("rollout-2026-12-11T06-09-59-{thread}.jsonl")).as_deref(), Some(thread));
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
    fn the_files_of_a_thread_in_order() {
        let id = |n: u32| format!("01a26570-7a00-7bc2-8cec-{n:012}");
        // File n is a rollout of thread 1; thread 1 itself is its first.
        let rel = |n: u32| match n {
            1 => format!("sessions/rollout-2026-12-11T01-00-00-{}.jsonl", id(1)),
            n => format!("sessions/rollout-2026-12-11T{n:02}-00-00-{}_{}.jsonl", id(1), id(n)),
        };
        // Each file, and the one it goes on from with where that one ends.
        let order = |files: &[(u32, Option<(u32, u64)>)], forked: bool| {
            let rels: Vec<String> = files.iter().map(|f| rel(f.0)).collect();
            let base = |r: &String| {
                let of = files.iter().find(|f| rel(f.0) == *r).unwrap().1;
                Ok(of.map(|(n, end)| Base { rollout: id(n), end, forked }))
            };
            let got = pieces(&id(1), &rels, base).unwrap();
            got.into_iter().map(|(r, end)| (files.iter().find(|f| rel(f.0) == r).unwrap().0, end)).collect::<Vec<_>>()
        };
        assert_eq!(order(&[(3, Some((2, 9))), (1, None), (2, Some((1, 5)))], false), [(1, Some(5)), (2, Some(9)), (3, None)]);
        // Taken back to before the second file even began.
        assert_eq!(order(&[(1, None), (2, Some((1, 5))), (3, Some((2, 4)))], false), [(1, Some(4)), (2, Some(4)), (3, None)]);
        // Two from the same place, and one that began anew.
        assert_eq!(order(&[(1, None), (2, Some((1, 5))), (3, Some((1, 5)))], false), [(1, Some(5)), (3, None)]);
        assert_eq!(order(&[(1, None), (2, None)], false), [(2, None)]);
        // The first file of a fork goes on from another session.
        assert_eq!(order(&[(1, Some((7, 3))), (2, Some((1, 5)))], true), [(1, Some(5)), (2, None)]);
        // One is missing.
        assert_eq!(order(&[(1, None), (3, Some((2, 9)))], false), [(1, None), (3, None)]);
        // Pointing at each other never ends otherwise.
        assert_eq!(order(&[(1, Some((2, 9))), (2, Some((1, 5)))], false), [(1, None), (2, None)]);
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
