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
        for entry in walkdir::WalkDir::new(&dir).max_depth(5).into_iter().flatten() {
            if !entry.file_type().is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy();
            if !name.starts_with("rollout-") {
                continue;
            }
            let Some(id) = id_from_name(&name) else { continue };
            let Some(s) = stat(&root.path, entry.path()) else { continue };
            match kind_of(entry.path()) {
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

enum Kind {
    /// Something you started in Codex (the app, the IDE or the CLI).
    Session,
    /// A thread spawned by another session.
    Child(String),
    /// `codex exec`, MCP calls, reviewers and other helpers that Codex itself
    /// doesn't list as conversations. Left alone.
    Background,
}

/// What a rollout is, from its first line (`session_meta`).
fn kind_of(path: &Path) -> Kind {
    use std::io::BufRead;
    let Ok(f) = std::fs::File::open(path) else { return Kind::Session };
    let mut line = String::new();
    let read = if path.extension().is_some_and(|e| e == "zst") {
        match zstd::stream::read::Decoder::new(f) {
            Ok(d) => std::io::BufReader::new(std::io::Read::take(d, 4 << 20)).read_line(&mut line),
            Err(e) => Err(e),
        }
    } else {
        std::io::BufReader::new(std::io::Read::take(f, 4 << 20)).read_line(&mut line)
    };
    if read.is_err() {
        return Kind::Session;
    }
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) else { return Kind::Session };
    if v["type"] != "session_meta" {
        return Kind::Session;
    }
    source_kind(&v["payload"]["source"])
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

pub fn describe(root: &Root, found: &Found) -> Result<(Meta, String)> {
    let f = found.files.first().ok_or_else(|| anyhow::anyhow!("empty"))?;
    let mut parsed = crate::transcript::parse_file(root.agent, &root.path.join(&f.rel), crate::transcript::SUMMARY_BUDGET)?;
    if let Some(name) = thread_names(&root.path).remove(&found.id) {
        parsed.meta.title = name;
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
    fn ids() {
        assert_eq!(
            id_from_name("rollout-2026-12-11T06-09-59-01a26570-7a00-7bc2-8cec-53bd8be7a328.jsonl").as_deref(),
            Some("01a26570-7a00-7bc2-8cec-53bd8be7a328")
        );
        assert!(id_from_name("rollout-x.jsonl.zst").is_none());
        assert!(id_from_name("rollout-2026-11-13T14-25-53-01a1d704-6ce0-70a1-9b5b-6a85ee986a04.jsonl.zst").is_some());
    }
}
