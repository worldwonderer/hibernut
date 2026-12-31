//! Antigravity (CLI `~/.gemini/antigravity-cli` and app `~/.gemini/antigravity`):
//! a session is `conversations/<id>.db` (SQLite, plus -wal/-shm while open;
//! older versions wrote `<id>.pb`, which only they can read), its
//! `brain/<id>/` folder and any `annotations/<id>*`. Titles come from
//! `conversation_summaries.db`, which we only ever open read-only.

use super::{stat, walk_files, Found, Meta, Names, Root};
use anyhow::Result;
use std::collections::HashMap;
use std::path::Path;

pub fn discover(root: &Root) -> Result<Vec<Found>> {
    discover_all(root, &Names::default())
}

pub fn discover_all(root: &Root, names: &Names) -> Result<Vec<Found>> {
    let conv = root.path.join("conversations");
    let mut ids: Vec<String> = vec![];
    let mut have: std::collections::HashSet<String> = std::collections::HashSet::new();
    if conv.is_dir() {
        for e in std::fs::read_dir(&conv)?.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if let Some(id) = name.strip_suffix(".db").or(name.strip_suffix(".pb")) {
                if have.insert(id.to_string()) {
                    ids.push(id.to_string());
                }
            }
        }
    }
    // Sessions that only have a brain folder (older versions) still count.
    let brain = root.path.join("brain");
    if brain.is_dir() {
        for e in std::fs::read_dir(&brain)?.flatten() {
            if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                let id = e.file_name().to_string_lossy().to_string();
                if id.len() >= 32 && have.insert(id.clone()) {
                    ids.push(id);
                }
            }
        }
    }
    let annotations = annotation_paths(root);
    let found = crate::util::par_map(ids, crate::util::io_threads(), |id| session(root, &annotations, names, id));
    Ok(found.into_iter().flatten().collect())
}

fn annotation_paths(root: &Root) -> Vec<std::path::PathBuf> {
    std::fs::read_dir(root.path.join("annotations")).map(|rd| rd.flatten().map(|e| e.path()).collect()).unwrap_or_default()
}

/// One session, without walking the others.
pub fn discover_one(root: &Root, id: &str) -> Option<Found> {
    if id.is_empty() || id.contains(['/', '\\']) || id.starts_with('.') {
        return None;
    }
    let conv = root.path.join("conversations");
    let known = conv.join(format!("{id}.db")).exists() || conv.join(format!("{id}.pb")).exists() || (id.len() >= 32 && root.path.join("brain").join(id).is_dir());
    if !known {
        return None;
    }
    session(root, &annotation_paths(root), &Names::default(), id.to_string())
}

fn session(root: &Root, annotations: &[std::path::PathBuf], names: &Names, id: String) -> Option<Found> {
    let conv = root.path.join("conversations");
    let brain = root.path.join("brain");
    let mut files = vec![];
    for suffix in [".db", ".db-wal", ".db-shm", ".pb"] {
        if let Some(s) = stat(&root.path, &conv.join(format!("{id}{suffix}"))) {
            files.push(s);
        }
    }
    let b = brain.join(&id);
    if b.is_dir() {
        walk_files(&root.path, &b, names, &mut files);
    }
    for a in annotations.iter().filter(|p| p.file_name().map(|n| n.to_string_lossy().starts_with(&id)).unwrap_or(false)) {
        if a.is_dir() {
            walk_files(&root.path, a, names, &mut files);
        } else if let Some(s) = stat(&root.path, a) {
            files.push(s);
        }
    }
    (!files.is_empty()).then(|| Found { agent: root.agent, root: root.label.clone(), id, files })
}

/// Whether all there is of a conversation is in the old format (given the names
/// of its files), so that its text can't be read.
pub fn only_old_format(files: &[String]) -> bool {
    let conversation = |end: &str| files.iter().any(|f| f.starts_with("conversations/") && f.ends_with(end));
    super::primary_file(super::AgentKind::Agy, "", files).is_none() && conversation(".pb") && !conversation(".db")
}

#[derive(Debug, Default, Clone)]
pub struct Summary {
    pub title: String,
    pub preview: String,
    pub steps: u32,
    pub workspace: String,
}

/// Read titles from conversation_summaries.db without taking any lock.
pub fn summaries(root: &Path) -> HashMap<String, Summary> {
    let mut map = HashMap::new();
    let db = root.join("conversation_summaries.db");
    if !db.exists() {
        return map;
    }
    let uri = format!("file:{}?mode=ro&immutable=1", db.display());
    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI;
    let Ok(conn) = rusqlite::Connection::open_with_flags(uri, flags) else { return map };
    let Ok(mut stmt) = conn.prepare("SELECT conversation_id, title, preview, step_count, workspace_uris FROM conversation_summaries")
    else {
        return map;
    };
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            Summary {
                title: r.get::<_, String>(1).unwrap_or_default(),
                preview: r.get::<_, String>(2).unwrap_or_default(),
                steps: r.get::<_, i64>(3).unwrap_or(0) as u32,
                workspace: r.get::<_, String>(4).unwrap_or_default(),
            },
        ))
    });
    if let Ok(rows) = rows {
        for (id, s) in rows.flatten() {
            map.insert(id, s);
        }
    }
    map
}

pub fn describe(root: &Root, found: &Found, summaries: &HashMap<String, Summary>) -> Result<(Meta, String)> {
    let mut meta = Meta::default();
    let mut text = String::new();
    if let Some(t) = found
        .files
        .iter()
        .find(|f| f.rel.ends_with("transcript_full.jsonl"))
        .or_else(|| found.files.iter().find(|f| f.rel.ends_with("transcript.jsonl")))
    {
        let parsed = crate::transcript::parse_file(root.agent, &root.path.join(&t.rel), crate::transcript::SUMMARY_BUDGET)?;
        text = crate::transcript::search_text(&parsed.turns, 200_000);
        meta = parsed.meta;
    }
    if let Some(s) = summaries.get(&found.id) {
        if !s.title.is_empty() {
            meta.title = s.title.clone();
            meta.title_derived = false;
        }
        if meta.first_user.is_empty() {
            meta.first_user = crate::redact::headline(&s.preview, 200);
        }
        if !s.workspace.is_empty() {
            meta.project = workspace_path(&s.workspace);
        }
        if meta.turns == 0 {
            meta.turns = s.steps;
        }
    }
    meta.origin = if root.label == "agy-ide" { crate::t!("Antigravity 应用", "Antigravity app") } else { "agy".into() };
    if meta.title.is_empty() {
        meta.title_derived = true;
        meta.title = crate::t!("Antigravity 会话 {}", "Antigravity session {}", super::short_id(&found.id));
    }
    Ok((meta, text))
}

/// workspace_uris is a list like `["file:///Users/me/app"]` (or a bare string).
fn workspace_path(raw: &str) -> String {
    let first = serde_json::from_str::<Vec<String>>(raw)
        .ok()
        .and_then(|v| v.into_iter().next())
        .unwrap_or_else(|| raw.split(',').next().unwrap_or("").to_string());
    first.trim().trim_start_matches("file://").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ws() {
        assert_eq!(workspace_path(r#"["file:///Users/me/app"]"#), "/Users/me/app");
        assert_eq!(workspace_path("file:///x"), "/x");
    }
}
