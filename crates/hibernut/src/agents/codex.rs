//! Codex: `~/.codex/sessions/YYYY/MM/DD/rollout-<time>-<id>.jsonl[.zst]` and
//! `~/.codex/archived_sessions/`. Thread names live in `session_index.jsonl`.

use super::{stat, Found, Meta, Root};
use anyhow::Result;
use std::collections::HashMap;
use std::path::Path;

pub fn discover(root: &Root) -> Result<Vec<Found>> {
    let mut out: Vec<Found> = vec![];
    let mut children: Vec<(String, super::FileStat)> = vec![];
    for sub in ["sessions", "archived_sessions"] {
        let dir = root.path.join(sub);
        if !dir.is_dir() {
            continue;
        }
        let mut rollouts = vec![];
        for entry in walkdir::WalkDir::new(&dir).max_depth(5).into_iter().flatten() {
            if !entry.file_type().is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy();
            if !name.starts_with("rollout-") {
                continue;
            }
            let Some(id) = id_from_name(&name) else { continue };
            rollouts.push((id, entry.into_path()));
        }
        let kinds = crate::util::par_map(rollouts, crate::util::io_threads(), |(id, path)| {
            let s = stat(&root.path, &path)?;
            Some((id, s, cached_kind(&path)))
        });
        for (id, s, kind) in kinds.into_iter().flatten() {
            match kind {
                Kind::Session => out.push(Found { agent: root.agent, root: root.label.clone(), id, files: vec![s] }),
                Kind::Child(parent) => children.push((parent, s)),
                Kind::Background => {}
            }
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

/// A rollout's first line never changes (the file is only appended to), so
/// remember what each one is instead of re-reading it on every scan.
fn cached_kind(path: &Path) -> Kind {
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<std::path::PathBuf, Kind>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(k) = cache.lock().unwrap().get(path) {
        return k.clone();
    }
    let (k, sure) = kind_of(path);
    // Codex may still be writing the first line; only remember a full one.
    if sure {
        cache.lock().unwrap().insert(path.to_path_buf(), k.clone());
    }
    k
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
fn kind_of(path: &Path) -> (Kind, bool) {
    use std::io::BufRead;
    let Ok(f) = std::fs::File::open(path) else { return (Kind::Session, false) };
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
        return (Kind::Session, false);
    }
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) else { return (Kind::Session, false) };
    if v["type"] != "session_meta" {
        return (Kind::Session, true);
    }
    (source_kind(&v["payload"]["source"]), true)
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

/// `rollout-2026-12-11T06-09-59-01a26570-7a00-7bc2-8cec-53bd8be7a328.jsonl` → the uuid.
pub fn id_from_name(name: &str) -> Option<String> {
    let stem = name.strip_suffix(".zst").unwrap_or(name);
    let stem = stem.strip_suffix(".jsonl")?;
    if stem.len() < 36 {
        return None;
    }
    let id = &stem[stem.len() - 36..];
    (id.chars().filter(|c| *c == '-').count() == 4).then(|| id.to_string())
}

/// id → latest thread name.
pub fn thread_names(root: &Path) -> HashMap<String, String> {
    let mut map = HashMap::new();
    if let Ok(text) = std::fs::read_to_string(root.join("session_index.jsonl")) {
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
    map
}

pub fn describe(root: &Root, found: &Found, names: &HashMap<String, String>) -> Result<(Meta, String)> {
    let f = found.files.first().ok_or_else(|| anyhow::anyhow!("empty"))?;
    let mut parsed = crate::transcript::parse_file(root.agent, &root.path.join(&f.rel), crate::transcript::SUMMARY_BUDGET)?;
    if let Some(name) = names.get(&found.id) {
        parsed.meta.title = name.clone();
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
        assert!(id_from_name("rollout-x.jsonl.zst").is_none());
        assert!(id_from_name("rollout-2026-11-13T14-25-53-01a1d704-6ce0-70a1-9b5b-6a85ee986a04.jsonl.zst").is_some());
    }
}
